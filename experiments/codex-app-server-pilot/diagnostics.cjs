'use strict';

const assert = require('node:assert/strict');
const { spawn, spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { performance } = require('node:perf_hooks');

const version = '0.177.3';
const samples = 7;
const deadlineMs = 8000;
const maxResponseBytes = 512 * 1024;

// These requests can inspect the existing managed login. Thread, turn, login,
// refresh and mutation methods never go through this diagnostic.
const metadata = [
    ['account/read', { refreshToken: false }],
    ['config/read', { includeLayers: true }],
    ['configRequirements/read', {}],
    ['account/rateLimits/read', {}],
    ['model/list', { limit: 100, includeHidden: false }],
];
const restrictionMethods = [
    'config/read', 'configRequirements/read', 'experimentalFeature/list',
];
// These are configuration controls for the named features. Codex may still
// expose built-in capabilities outside this list under its sandbox policy.
const restrictedFeatures = [
    'goals', 'shell_tool', 'unified_exec', 'shell_snapshot', 'code_mode',
    'hooks', 'plugins', 'apps', 'browser_use', 'in_app_browser', 'multi_agent',
    'multi_agent_v2', 'memories', 'image_generation', 'view_image',
    'skill_mcp_dependency_install', 'skill_search', 'standalone_web_search',
];

function locate(binary) {
    if (binary) {
        assert.ok(path.isAbsolute(binary) && path.basename(binary).toLowerCase() === 'codex.exe');
        return fs.realpathSync(binary);
    }
    const roots = (process.env.PATH ?? '').split(path.delimiter)
        .filter((root) => path.isAbsolute(root) && path.resolve(root) !== process.cwd());
    if (path.isAbsolute(process.env.APPDATA ?? '')) {
        roots.push(path.join(process.env.APPDATA, 'npm'));
    }
    const target = { x64: 'x86_64-pc-windows-msvc', arm64: 'aarch64-pc-windows-msvc' }[process.arch];
    assert.ok(target);
    for (const root of roots) {
        const packages = path.join(root, 'node_modules', '@openai');
        const candidates = [path.join(root, 'codex.exe')];
        for (const npmRoot of [path.join(packages, 'codex', 'node_modules', '@openai'), packages]) {
            candidates.push(path.join(npmRoot, `codex-win32-${process.arch}`, 'vendor', target, 'bin', 'codex.exe'));
        }
        for (const candidate of candidates) {
            if (fs.statSync(candidate, { throwIfNoEntry: false })?.isFile()) {
                return fs.realpathSync(candidate);
            }
        }
    }
    throw new Error('CLI unavailable');
}

function childOptions(cwd) {
    const env = {};
    for (const key of ['HOME', 'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'SystemRoot', 'WINDIR',
        'ProgramData', 'ProgramFiles', 'ProgramFiles(x86)', 'TEMP', 'TMP', 'TMPDIR', 'CODEX_HOME']) {
        if (path.isAbsolute(process.env[key] ?? '')) {
            env[key] = process.env[key];
        }
    }
    return { cwd, env, windowsHide: true };
}

function appServer(binary, options, args = [], methods = metadata.map(([name]) => name)) {
    const child = spawn(binary, ['app-server', '--stdio',
        '--config', 'check_for_update_on_startup=false',
        '--config', 'analytics.enabled=false',
        '--config', 'feedback.enabled=false',
        ...args,
    ], {
        ...options,
        stdio: ['pipe', 'pipe', 'ignore'],
    });
    const exited = new Promise((resolve) => child.once('close', resolve));
    child.stdout.setEncoding('utf8');
    let pending;
    let id = 0;
    let frame = '';
    let closed = false;
    function fail() {
        closed = true;
        if (pending) {
            clearTimeout(pending.timer);
            pending.reject(new Error('Metadata connection failed'));
            pending = undefined;
        }
        child.kill();
    }
    child.on('error', fail);
    child.on('exit', fail);
    child.stdin.on('error', fail);
    child.stdout.on('data', (chunk) => {
        frame += chunk;
        if (Buffer.byteLength(frame) > maxResponseBytes) return fail();
        let newline;
        while ((newline = frame.indexOf('\n')) !== -1) {
            let message;
            try {
                message = JSON.parse(frame.slice(0, newline));
            } catch {
                return fail();
            }
            frame = frame.slice(newline + 1);
            if (message === null || typeof message !== 'object' || Array.isArray(message)) return fail();
            if (!Object.hasOwn(message, 'id') && typeof message.method === 'string') continue;
            if (!pending || message.id !== pending.id || Object.hasOwn(message, 'method')) return fail();
            const reply = pending;
            pending = undefined;
            clearTimeout(reply.timer);
            if (Object.hasOwn(message, 'error')) {
                reply.resolve(null);
            } else if (message.result && typeof message.result === 'object' && !Array.isArray(message.result)) {
                reply.resolve(message.result);
            } else {
                reply.reject(new Error('Invalid metadata reply'));
                return fail();
            }
        }
    });
    const write = (message) => child.stdin.write(JSON.stringify(message) + '\n');
    return {
        request(method, params) {
            assert.ok(method === 'initialize' || methods.includes(method));
            assert.ok(!closed && !pending);
            return new Promise((resolve, reject) => {
                pending = { id: ++id, resolve, reject, timer: setTimeout(fail, deadlineMs) };
                write({ method, id, params });
            });
        },
        initialized() { write({ method: 'initialized' }); },
        async close() {
            child.kill();
            await exited;
        },
    };
}

function reportStatus([account, status, requirementsReply, usage, catalog]) {
    const auth = account?.account?.type === 'chatgpt' && account.requiresOpenaiAuth === true;
    const config = status?.config;
    const requirements = requirementsReply?.requirements;
    const nativeRouteMetadata = Boolean(auth && config && requirements !== undefined &&
        [config, requirements ?? {}].every((layer) =>
            [layer.model_provider, layer.modelProvider].every((value) => value == null || value === 'openai') &&
            [layer.openai_base_url, layer.openaiBaseUrl,
                layer.model_providers?.openai, layer.modelProviders?.openai].every((value) => value == null) &&
            [layer.chatgpt_base_url, layer.chatgptBaseUrl].every((value) =>
                value == null || /^https:\/\/chatgpt\.com\/backend-api\/?$/.test(value))));
    return {
        chatgptAuthReported: auth,
        nativeRouteMetadata,
        allowanceSnapshotReported: Boolean(usage?.rateLimits),
        ordinaryUsageAllowed: typeof usage?.ordinaryUsageAllowed === 'boolean' ? usage.ordinaryUsageAllowed : null,
        catalogPageReported: Array.isArray(catalog?.data),
    };
}

function creditState(snapshot) {
    const credits = snapshot?.credits;
    if (credits === undefined) return { state: 'missing' };
    if (credits === null) return { state: 'null' };
    if (typeof credits !== 'object' || Array.isArray(credits)) return { state: 'malformed' };
    const flag = (name) => typeof credits[name] === 'boolean' ? credits[name]
        : Object.hasOwn(credits, name) ? 'malformed' : 'missing';
    const balance = credits.balance;
    let balanceState = 'malformed';
    if (!Object.hasOwn(credits, 'balance')) balanceState = 'missing';
    else if (balance === null) balanceState = 'null';
    else if (typeof balance === 'string' && /^(?:\d+\.?\d*|\.\d+)(?![\s\S])/.test(balance)) {
        balanceState = /[1-9]/.test(balance) ? 'positive' : 'zero';
    }
    return { state: 'reported', hasCredits: flag('hasCredits'), unlimited: flag('unlimited'), balance: balanceState };
}

async function creditProbe(binary, options) {
    const server = appServer(binary, options);
    try {
        assert.ok(await server.request('initialize', {
            clientInfo: { name: 'dataforge-codex-pilot', version: '0.1.0' },
        }));
        server.initialized();
        const responses = [];
        for (const [method, params] of metadata) responses.push(await server.request(method, params));
        const [account, , , usage] = responses;
        const accountId = account?.account?.id;
        const usageAccountId = usage?.accountId;
        const identified = (value) => typeof value === 'string' && value.length > 0;
        const snapshots = usage?.rateLimitsByLimitId;
        const validBuckets = snapshots && typeof snapshots === 'object' && !Array.isArray(snapshots);
        const codex = validBuckets && Object.hasOwn(snapshots, 'codex') ? creditState(snapshots.codex) : null;
        const root = creditState(usage?.rateLimits);
        const spendControl = (snapshot) => typeof snapshot?.spendControlReached === 'boolean'
            ? snapshot.spendControlReached : null;
        const others = validBuckets ? Object.entries(snapshots)
            .filter(([name]) => name !== 'codex')
            .map(([, snapshot]) => creditState(snapshot))
            .filter(({ state }) => state !== 'missing' && state !== 'null') : [];
        console.log(JSON.stringify({
            version, mode: 'redacted standalone allowance metadata',
            ...reportStatus(responses),
            accountIdReported: identified(accountId),
            allowanceAccountIdReported: identified(usageAccountId),
            accountIdsMatch: identified(accountId) && identified(usageAccountId) ? accountId === usageAccountId : null,
            rootCredits: root,
            codexCredits: codex,
            rootSpendControlReached: spendControl(usage?.rateLimits),
            codexSpendControlReached: spendControl(validBuckets ? snapshots.codex : null),
            rootAndCodexCreditStatesAgree: codex ? JSON.stringify(root) === JSON.stringify(codex) : null,
            otherBucketCreditStates: others,
        }, null, 2));
    } finally {
        await server.close();
    }
}

function distribution(values) {
    const ordered = [...values].sort((a, b) => a - b);
    const round = (n) => Number(n.toFixed(1));
    return {
        median: round(ordered[Math.floor(ordered.length / 2)]),
        min: round(ordered[0]),
        max: round(ordered.at(-1)),
    };
}

async function restrictionProbe(binary, options) {
    // This home is disposable and contains no Codex auth, rollout, or MCP
    // configuration. File auth prevents use of an existing credential store.
    const home = fs.mkdtempSync(path.join(os.tmpdir(), 'dataforge-codex-restrictions-'));
    const args = [
        '--config', 'cli_auth_credentials_store="file"',
        '--config', 'approval_policy="never"',
        '--config', 'sandbox_mode="read-only"',
        '--config', 'allow_login_shell=false',
        '--config', 'shell_environment_policy.inherit="none"',
        '--config', 'project_doc_max_bytes=0',
        '--config', 'web_search="disabled"',
        '--config', 'mcp_servers={}',
        '--config', 'otel.exporter="none"',
        '--config', 'otel.trace_exporter="none"',
        '--config', 'otel.metrics_exporter="none"',
        '--enable', 'skip_host_skill_discovery',
        ...restrictedFeatures.flatMap((feature) => ['--disable', feature]),
    ];
    try {
        fs.writeFileSync(path.join(home, 'config.toml'), '[features]\ngoals = true\nshell_tool = true\nunified_exec = true\n', { flag: 'wx' });
        const reports = [];
        // Relaunch against the same synthetic home so a user layer cannot
        // silently re-enable the named controls after process replacement.
        for (let generation = 0; generation < 2; generation++) {
            const server = appServer(binary, {
                ...options,
                env: { ...options.env, CODEX_HOME: home },
            }, args, restrictionMethods);
            try {
                assert.ok(await server.request('initialize', {
                    clientInfo: { name: 'dataforge-codex-pilot', version: '0.1.0' },
                }));
                server.initialized();
                const status = await server.request('config/read', { includeLayers: true });
                const requirements = await server.request('configRequirements/read', {});
                const features = await server.request('experimentalFeature/list', { limit: 1000 });
                const config = status?.config;
                const userLayer = status?.layers?.find((layer) => layer.name?.type === 'user');
                const controls = {
                    syntheticUserLayerFound: ['goals', 'shell_tool', 'unified_exec'].every(
                        (name) => userLayer?.config?.features?.[name] === true,
                    ),
                    goalsDisabled: config?.features?.goals === false &&
                        features?.data?.some((row) => row.name === 'goals' && row.enabled === false) === true,
                    listedFeaturesDisabled: restrictedFeatures.every((name) =>
                        config?.features?.[name] === false &&
                        requirements?.requirements?.featureRequirements?.[name] !== true),
                    featureCatalogComplete: Array.isArray(features?.data) && features.nextCursor == null,
                    requirementsReported: Boolean(requirements && Object.hasOwn(requirements, 'requirements')),
                    noConfiguredMcp: config?.mcp_servers == null ||
                        Object.keys(config.mcp_servers).length === 0,
                    restrictedRuntimeConfig: config?.approval_policy === 'never' &&
                        config?.sandbox_mode === 'read-only' && config?.web_search === 'disabled' &&
                        config?.allow_login_shell === false && config?.project_doc_max_bytes === 0 &&
                        config?.features?.skip_host_skill_discovery === true,
                };
                reports.push(controls);
            } finally {
                await server.close();
            }
        }
        console.log(JSON.stringify({ version, mode: 'effective restriction metadata', starts: reports }, null, 2));
        if (reports.some((checks) => Object.values(checks).some((passed) => !passed))) {
            throw new Error('Missing restriction evidence');
        }
    } finally {
        fs.rmSync(home, { recursive: true, force: true });
    }
}

async function main() {
    assert.equal(process.platform, 'win32');
    const args = process.argv.slice(2);
    const restrictions = args[0] === '--restrictions';
    const credits = args[0] === '--credits';
    if (restrictions || credits) args.shift();
    assert.ok(args.length <= 1);
    const binary = locate(args[0]);
    const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'dataforge-codex-diagnostics-'));
    try {
        const options = childOptions(cwd);
        function run(args) {
            const result = spawnSync(binary, args, {
                ...options,
                stdio: ['ignore', 'pipe', 'ignore'],
                timeout: deadlineMs,
                maxBuffer: maxResponseBytes,
                encoding: 'utf8',
            });
            assert.equal(result.status, 0);
            return result.stdout;
        }
        assert.equal(run(['--version']).trim(), `codex-cli ${version}`);
        if (restrictions) return await restrictionProbe(binary, options);
        if (credits) return await creditProbe(binary, options);
        const initMs = [], execMs = [], freshPassMs = [], warmPassMs = [];
        const warmMethodMs = Object.fromEntries(metadata.map(([method]) => [method, []]));
        const statuses = [];
        async function probe(server, warm) {
            const pass = performance.now();
            const responses = [];
            for (const [method, params] of metadata) {
                const started = performance.now();
                responses.push(await server.request(method, params));
                if (warm) warmMethodMs[method].push(performance.now() - started);
            }
            statuses.push(reportStatus(responses));
            return performance.now() - pass;
        }
        for (let sample = 0; sample < samples; sample++) {
            const coldExec = performance.now();
            run(['exec', '--ephemeral', '--json', '--help']);
            execMs.push(performance.now() - coldExec);
            const coldServer = performance.now();
            const server = appServer(binary, options);
            try {
                assert.ok(await server.request('initialize', {
                    clientInfo: { name: 'dataforge-codex-pilot', version: '0.1.0' },
                }));
                server.initialized();
                initMs.push(performance.now() - coldServer);
                freshPassMs.push(await probe(server, false) + initMs.at(-1));
                if (sample === samples - 1) {
                    for (let repeat = 0; repeat < samples; repeat++) warmPassMs.push(await probe(server, true));
                }
            } finally {
                await server.close();
            }
        }
        console.log(JSON.stringify({
            version, samplesPerTiming: samples,
            milliseconds: {
                coldExecHelp: distribution(execMs),
                coldAppServerInitialize: distribution(initMs),
                coldAppServerMetadataWithInitialize: distribution(freshPassMs),
                warmAppServerMetadata: distribution(warmPassMs),
                warmMethods: Object.fromEntries(Object.entries(warmMethodMs)
                    .map(([method, values]) => [method, distribution(values)])),
            },
            metadataPasses: statuses.length,
            metadataStatusCounts: Object.fromEntries(Object.keys(statuses[0]).map((key) => [
                key, statuses.filter((status) => status[key] === true).length,
            ])),
        }, null, 2));
    } finally {
        fs.rmdirSync(cwd);
    }
}

main().catch(() => {
    console.error(`Read-only diagnostic failed. Check the installed Codex ${version} binary and metadata availability.`);
    process.exitCode = 1;
});
