import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const dataDir = await mkdtemp(path.join(tmpdir(), 'harness-smoke-'));
const targetDir = process.env.CARGO_TARGET_DIR
  ? path.resolve(root, process.env.CARGO_TARGET_DIR)
  : path.join(root, 'backend', 'target');
const binary = path.join(targetDir, 'debug', `harness-evaluation${process.platform === 'win32' ? '.exe' : ''}`);
let service;
let logs = '';
let checks = 0;
let privateCalls = 0;
let privateSamples = [];
let requestMode = 'success';
const roleCalls = { business: 0, judge: 0, proposer: 0 };
const modelRequests = [];
const httpRequests = [];
const fixtureServer = createServer(async (req, res) => {
  let raw = '';
  for await (const chunk of req) raw += chunk;
  if (req.url?.startsWith('/request-echo')) {
    const body = raw ? JSON.parse(raw) : null;
    httpRequests.push({ method: req.method, url: req.url, body });
    res.writeHead(200, { 'Content-Type': 'application/json', 'X-Fixture': 'http-chain' });
    res.end(JSON.stringify({ id: 42, received: body, method: req.method, url: req.url }));
    return;
  }
  const body = JSON.parse(raw || '{}');
  privateCalls += 1;
  privateSamples.push(body.sample_id);
  const role = body.operation === 'judge' ? 'judge' : body.operation === 'propose_prompt' ? 'proposer' : 'business';
  roleCalls[role] += 1;
  modelRequests.push({ role, ...body });
  if (role === 'proposer') {
    if (requestMode === 'slow_proposal') await delay(600);
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ output: { content: 'OPTIMIZED 保留原文全部关键事实。\n{{article}}', change_reason: '本地契约验收候选' }, model_called: false, fixture: true }));
    return;
  }
  if (role === 'judge') {
    const prediction = String(body.input?.candidate_output ?? '');
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ output: {
      score: requestMode === 'invalid_judge' ? 999 : prediction.includes('电能') ? 5 : 3,
      reason: '本地评分器契约验收', evidence: ['原文包含光能转化为电能。'],
    }, model_called: false, fixture: true }));
    return;
  }
  if (requestMode === 'slow') await delay(600);
  if (requestMode === 'unauthorized' || (requestMode === 'mixed' && body.sample_id?.endsWith('1'))) {
    res.writeHead(401, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: 'fixture unauthorized' }));
    return;
  }
  res.writeHead(200, { 'Content-Type': 'application/json' });
  const output = ['automatic', 'slow_proposal'].includes(requestMode)
    ? String(body.prompt).includes('OPTIMIZED') ? '太阳能电池将光能转化为电能。' : '太阳能。'
    : body.sample_id?.endsWith('1') ? '缺少事实。' : '太阳能电池将光能转化为电能。';
  res.end(JSON.stringify({ output, model_called: false, fixture: true }));
});

async function listen(server) {
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  return server.address().port;
}

const fixturePort = await listen(fixtureServer);
const reserve = createServer();
const port = await listen(reserve);
await new Promise(resolve => reserve.close(resolve));
const base = `http://127.0.0.1:${port}/api/v1`;

async function startService() {
  let spawnError;
  service = spawn(binary, [], {
    cwd: root,
    env: {
      ...process.env,
      HARNESS_BIND: `127.0.0.1:${port}`,
      HARNESS_DATA_DIR: dataDir,
      HARNESS_STATIC_DIR: process.argv.includes('--preview') ? path.join(root, 'frontend', 'dist') : path.join(dataDir, 'static'),
      RUST_LOG: 'warn',
    },
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  });
  service.stdout.on('data', chunk => { logs += chunk; });
  service.stderr.on('data', chunk => { logs += chunk; });
  service.on('error', error => { logs += error.message; spawnError = error; });
  for (let i = 0; i < 100; i += 1) {
    if (spawnError) throw spawnError;
    if (service.exitCode !== null) throw new Error(`服务启动失败 (${service.exitCode})\n${logs}`);
    try {
      const response = await fetch(`${base}/health`);
      if (response.ok) return;
    } catch {}
    await delay(100);
  }
  throw new Error(`服务未就绪\n${logs}`);
}

async function stopService() {
  if (!service?.pid || service.exitCode !== null) return;
  const exited = new Promise(resolve => service.once('exit', resolve));
  service.kill();
  await exited;
}

async function api(route, { method = 'GET', body, status = 200, key } = {}) {
  const response = await fetch(`${base}${route}`, {
    method,
    headers: { 'Content-Type': 'application/json', ...(key ? { 'Idempotency-Key': key } : {}) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await response.text();
  assert.equal(response.status, status, `${method} ${route}: ${response.status} ${raw}`);
  assert.match(response.headers.get('content-type') ?? '', /application\/json/, route);
  return JSON.parse(raw);
}

async function rejects(route, body) {
  const response = await fetch(`${base}${route}`, {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
  });
  assert.ok([400, 409, 422].includes(response.status), `应拒绝 ${route}: ${response.status} ${await response.text()}`);
}

function passed(name) {
  checks += 1;
  process.stdout.write(`PASS ${name}\n`);
}

async function terminal(id) {
  for (let i = 0; i < 150; i += 1) {
    const run = await api(`/runs/${id}`);
    if (['completed', 'failed', 'cancelled'].includes(run.status)) return run;
    await delay(100);
  }
  throw new Error(`运行未结束: ${id}`);
}

async function sessionTerminal(id) {
  for (let i = 0; i < 150; i += 1) {
    const session = await api(`/optimization-sessions/${id}`);
    if (['completed', 'failed', 'cancelled'].includes(session.status)) return session;
    await delay(100);
  }
  throw new Error(`候选验证未结束: ${id}`);
}

async function evaluationTerminal(id) {
  for (let i = 0; i < 150; i += 1) {
    const evaluation = await api(`/evaluations/${id}`);
    if (['completed', 'failed', 'cancelled'].includes(evaluation.status)) return evaluation;
    await delay(100);
  }
  throw new Error(`重评未结束: ${id}`);
}

try {
  await mkdir(path.join(dataDir, 'static'));
  await writeFile(path.join(dataDir, 'static', 'index.html'), '<!doctype html><html><body>HTTP acceptance fixture</body></html>');
  await startService();
  const health = await api('/health');
  assert.equal(health.status, 'ok');
  await api('/not-a-route', { status: 404 });
  const page = await fetch(`http://127.0.0.1:${port}/runs/direct-access`);
  assert.equal(page.status, 200);
  assert.match(await page.text(), /<html/);
  passed('服务、API 错误和页面子路由');

  assert.equal((await api('/projects/local/runs')).length, 0);
  const prompts = await api('/projects/local/prompts');
  const workflows = await api('/projects/local/workflows');
  const connectors = await api('/projects/local/connectors');
  assert.ok(prompts.length && workflows.length);
  assert.ok(connectors.some(connector => connector.type === 'replay'));
  passed('初始配置，无虚构运行');

  assert.equal(health.capabilities.openai_oauth, true);
  assert.equal((await api('/openai/oauth')).status, 'disconnected');
  const oauthLogin = await api('/openai/oauth/login', { method: 'POST', body: {} });
  const authUrl = new URL(oauthLogin.auth_url);
  assert.equal(authUrl.origin, 'https://auth.openai.com');
  assert.equal(authUrl.searchParams.get('code_challenge_method'), 'S256');
  const pendingAuth = await api('/openai/oauth');
  assert.equal(pendingAuth.status, 'pending');
  assert.equal(pendingAuth.login.id, oauthLogin.login_id);
  assert.ok(!Object.hasOwn(pendingAuth, 'auth_url'));
  const callback = new URL(authUrl.searchParams.get('redirect_uri'));
  assert.equal(callback.hostname, '127.0.0.1');
  callback.searchParams.set('state', authUrl.searchParams.get('state'));
  callback.searchParams.set('error', 'access_denied');
  const declined = await fetch(callback);
  assert.equal(declined.status, 400);
  assert.equal(declined.headers.get('cache-control'), 'no-store');
  const declinedState = await api('/openai/oauth');
  assert.equal(declinedState.login.status, 'error');
  assert.equal(declinedState.account, null);
  const retryLogin = await api('/openai/oauth/login', { method: 'POST', body: {} });
  await api(`/openai/oauth/login/${retryLogin.login_id}/cancel`, { method: 'POST', body: {} });
  assert.equal((await api('/openai/oauth')).login.status, 'cancelled');
  await api('/projects/local/connectors', { method: 'POST', body: {
    type: 'openai_oauth', name: '未授权模型', account_id: 'missing', model: 'fixture-model',
  }, status: 409 });
  await api('/openai/oauth/logout', { method: 'POST', body: {} });
  passed('OpenAI OAuth 登录、拒绝、取消及账户前置校验（无真实授权）');

  const samples = Array.from({ length: 6 }, (_, index) => ({
    id: `smoke-${index + 1}`,
    input: { article: '太阳能电池将光能转化为电能。硅材料吸收光子后产生电荷，电荷沿电路流动形成电流。' },
    target: { summary: '太阳能电池利用硅材料将光能转化为电能。', keywords: ['太阳能', '电能'] },
    split: ['optimization', 'optimization', 'validation', 'validation', 'test', 'test'][index],
    group_key: `source-${index + 1}`,
    metadata: { genre: '科普' },
  }));
  const importBody = lines => ({ name: 'API 验收', jsonl: lines.map(line => JSON.stringify(line)).join('\n') });
  await rejects('/projects/local/dataset-imports', { name: 'bad', jsonl: '{bad json' });
  await rejects('/projects/local/dataset-imports', importBody([samples[0], samples[0]]));
  await rejects('/projects/local/dataset-imports', importBody([samples[0], { ...samples[1], group_key: samples[0].group_key, split: 'test' }]));
  await rejects('/projects/local/dataset-imports', importBody([{ ...samples[0], input: { article: '' } }]));
  assert.equal((await api('/projects/local/datasets')).filter(item => !item.is_ungrouped).length, 0);
  passed('导入整批校验与来源分组隔离');

  const dataset = await api('/projects/local/dataset-imports', { method: 'POST', body: importBody(samples), status: 201 });
  const snapshot = await api(`/datasets/${dataset.id}/snapshots`, { method: 'POST', body: {}, status: 201 });
  const detail = await api(`/datasets/${dataset.id}`);
  assert.equal(detail.samples.length, 6);
  assert.equal(snapshot.sample_count, 6);
  assert.ok(snapshot.hash);
  passed('数据导入、样本查询与冻结快照');

  const prompt = prompts[0];
  const baselineVersion = prompt.versions.find(version => version.id === prompt.current_version_id) ?? prompt.versions[0];
  const workflow = workflows[0].versions[0];
  await rejects(`/workflows/${workflows[0].id}/versions`, {
    nodes: [{ id: 'a', type: 'agent', operation: 'summary' }, { id: 'b', type: 'script', operation: 'clean_text' }],
    edges: [['a', 'b'], ['b', 'a']], output_node: 'a',
  });
  passed('DAG 循环拒绝');

  const runBody = {
    snapshot_id: snapshot.id, workflow_version_id: workflow.id,
    prompt_version_id: baselineVersion.id, connector_id: connectors.find(connector => connector.type === 'replay').id,
    kind: 'baseline',
  };
  const run = await api('/projects/local/runs', { method: 'POST', body: runBody, key: 'smoke-run', status: 202 });
  const duplicate = await api('/projects/local/runs', { method: 'POST', body: runBody, key: 'smoke-run', status: 202 });
  assert.equal(run.id, duplicate.id);
  await api('/projects/local/runs', { method: 'POST', body: { ...runBody, kind: 'candidate' }, key: 'smoke-run', status: 409 });
  const completed = await terminal(run.id);
  assert.equal(completed.status, 'completed');
  assert.equal(completed.total, 6);
  assert.equal(completed.processed, 6);
  assert.equal(completed.succeeded + completed.failed, completed.total);
  assert.equal(completed.samples.length, 6);
  assert.ok(completed.samples.every(sample => sample.nodes.length === workflow.nodes.length));
  assert.ok(completed.samples.every(sample => sample.nodes.every(node => node.attempts?.length > 0)));
  assert.ok(completed.metrics.length);
  passed('运行、节点尝试、规则指标与提交幂等');

  const reportBefore = await api(`/runs/${run.id}/report`);
  const candidate = await api(`/prompts/${prompt.id}/versions`, {
    method: 'POST', status: 201,
    body: { content: `${baselineVersion.content}\n保留关键事实，不添加无依据内容。`, parent_id: baselineVersion.id, change_reason: 'API 验收候选' },
  });
  assert.notEqual(candidate.id, baselineVersion.id);
  const activated = await api(`/prompts/${prompt.id}/activations`, {
    method: 'POST', body: { version_id: candidate.id, expected_current_version_id: prompt.current_version_id, reason: '手工验收' },
  });
  assert.equal(activated.current_version_id, candidate.id);
  await api(`/prompts/${prompt.id}/activations`, {
    method: 'POST', status: 409,
    body: { version_id: baselineVersion.id, expected_current_version_id: prompt.current_version_id, reason: '过期指针' },
  });
  await api(`/prompts/${prompt.id}/activations`, {
    method: 'POST', body: { version_id: baselineVersion.id, expected_current_version_id: candidate.id, reason: '回滚验收' },
  });
  const after = await api(`/runs/${run.id}`);
  assert.equal(after.prompt_version_id, baselineVersion.id);
  assert.deepEqual(after.manifest, completed.manifest);
  assert.deepEqual(await api(`/runs/${run.id}/report`), reportBefore);
  passed('不可变版本、CAS 激活、回滚与历史运行冻结');

  const competing = await api(`/prompts/${prompt.id}/versions`, {
    method: 'POST', status: 201,
    body: { content: `${baselineVersion.content}\n逐句核对。`, parent_id: baselineVersion.id, change_reason: '并发验收' },
  });
  const activationResponses = await Promise.all([candidate.id, competing.id].map(versionId => fetch(`${base}/prompts/${prompt.id}/activations`, {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ version_id: versionId, expected_current_version_id: baselineVersion.id, reason: '并发激活' }),
  })));
  assert.deepEqual(activationResponses.map(response => response.status).sort(), [200, 409]);
  const winningPrompt = (await api('/projects/local/prompts')).find(item => item.id === prompt.id);
  await api(`/prompts/${prompt.id}/activations`, {
    method: 'POST', body: { version_id: baselineVersion.id, expected_current_version_id: winningPrompt.current_version_id, reason: '并发验收后恢复' },
  });
  passed('并发版本激活最多一个成功');

  await rejects('/projects/local/optimization-sessions', {
    baseline_run_id: run.id, candidate_version_id: candidate.id,
    max_rounds: 1, max_calls: 100, min_improvement: 2,
  });
  passed('Replay 不接受提示词候选优化');

  const eventResponse = await fetch(`${base}/runs/${run.id}/events?cursor=0`, { signal: AbortSignal.timeout(4000) });
  assert.match(eventResponse.headers.get('content-type') ?? '', /text\/event-stream/);
  const eventReader = eventResponse.body.getReader();
  const firstEvent = await eventReader.read();
  const eventText = new TextDecoder().decode(firstEvent.value);
  assert.match(eventText, /id:/);
  assert.match(eventText, /event: run/);
  assert.ok(!eventText.includes(samples[0].input.article));
  await eventReader.cancel();
  passed('持久 SSE 事件回放，不传全文');

  const connector = await api('/projects/local/connectors', {
    method: 'POST', status: 201,
    body: { name: '本地 HTTP 验收', type: 'private_http', endpoint: `http://127.0.0.1:${fixturePort}/agent`, response_path: 'output', timeout_ms: 3000 },
  });
  requestMode = 'mixed';
  const mixedRun = await api('/projects/local/runs', {
    method: 'POST', status: 202, body: { ...runBody, connector_id: connector.id, kind: 'diagnostic' },
  });
  const mixed = await terminal(mixedRun.id);
  assert.equal(mixed.succeeded, 5);
  assert.equal(mixed.failed, 1);
  assert.ok(Math.abs(mixed.score - 500 / 6) < 0.00001);
  const successMetric = mixed.metrics.find(metric => metric.key === 'sample_success');
  assert.equal(successMetric.denominator, 6);
  assert.equal(successMetric.numerator, 5);
  assert.ok(Math.abs(successMetric.value - 5 / 6) < 0.00001);
  passed('混合成功与失败按全部应执行样本汇总');

  const sessionBody = {
    baseline_run_id: mixedRun.id, candidate_version_id: candidate.id,
    max_rounds: 1, max_calls: 4, min_improvement: 2,
  };
  await rejects('/projects/local/optimization-sessions', { ...sessionBody, max_calls: 1 });
  privateCalls = 0;
  privateSamples = [];
  const session = await api('/projects/local/optimization-sessions', { method: 'POST', body: sessionBody, status: 202, key: 'candidate-session' });
  const repeatedSession = await api('/projects/local/optimization-sessions', { method: 'POST', body: sessionBody, status: 202, key: 'candidate-session' });
  assert.equal(session.id, repeatedSession.id);
  await api('/projects/local/optimization-sessions', { method: 'POST', body: { ...sessionBody, min_improvement: 3 }, status: 409, key: 'candidate-session' });
  const validated = await sessionTerminal(session.id);
  assert.equal(validated.status, 'completed');
  assert.equal(validated.calls_used, 4);
  assert.equal(validated.calls_reserved, 0);
  assert.equal(validated.improvement, 0);
  assert.equal(validated.decision, 'rejected');
  assert.equal(validated.automatic_activation, false);
  assert.equal(validated.comparison_split, 'validation');
  assert.ok(privateSamples.every(sampleId => !['smoke-5', 'smoke-6'].includes(sampleId)));
  assert.equal(privateCalls, 4);
  const candidateRun = await api(`/runs/${validated.candidate_run_id}`);
  assert.equal(candidateRun.total, 4);
  assert.equal(candidateRun.snapshot_id, mixed.snapshot_id);
  assert.deepEqual(candidateRun.manifest.workflow, mixed.manifest.workflow);
  assert.deepEqual(candidateRun.manifest.connector, mixed.manifest.connector);
  assert.deepEqual(candidateRun.manifest.evaluation_suite, mixed.manifest.evaluation_suite);
  assert.equal((await api('/projects/local/prompts')).find(item => item.id === prompt.id).current_version_id, baselineVersion.id);
  passed('候选预算、幂等、配对比较、测试集排除与禁止自动激活');

  requestMode = 'unauthorized';
  privateCalls = 0;
  const failedRun = await api('/projects/local/runs', {
    method: 'POST', status: 202, body: { ...runBody, connector_id: connector.id, kind: 'diagnostic' },
  });
  const failure = await terminal(failedRun.id);
  assert.equal(failure.failed, failure.total);
  assert.equal(failure.score, 0);
  assert.equal(failure.samples.length, 6);
  assert.ok(failure.samples.every(sample => sample.score === 0));
  assert.ok(failure.samples.every(sample => sample.nodes.some(node => node.status === 'failed')));
  assert.ok(privateCalls <= failure.total, '401 鉴权失败不应重试');
  assert.equal(failure.cost, null, '未知 HTTP 成本不得记零');
  passed('HTTP 失败留档、下游跳过、失败计零与未知成本');

  requestMode = 'slow';
  privateCalls = 0;
  const sessionToCancel = await api('/projects/local/optimization-sessions', { method: 'POST', status: 202, body: sessionBody });
  for (let i = 0; i < 40 && privateCalls === 0; i += 1) await delay(50);
  await api(`/optimization-sessions/${sessionToCancel.id}/cancel`, { method: 'POST', body: {} });
  const cancelledSessionRun = await terminal(sessionToCancel.candidate_run_id);
  assert.equal(cancelledSessionRun.status, 'cancelled');
  const cancelledSession = await api(`/optimization-sessions/${sessionToCancel.id}`);
  assert.equal(cancelledSession.status, 'cancelled');
  assert.ok(cancelledSession.calls_used > 0);
  assert.equal(cancelledSession.calls_reserved, 0);
  passed('候选取消仍结算已发出的调用');

  privateCalls = 0;
  const toCancel = await api('/projects/local/runs', { method: 'POST', status: 202, body: { ...runBody, connector_id: connector.id } });
  for (let i = 0; i < 40 && privateCalls === 0; i += 1) await delay(50);
  await api(`/runs/${toCancel.id}/cancel`, { method: 'POST', body: {} });
  const cancelled = await terminal(toCancel.id);
  assert.equal(cancelled.status, 'cancelled');
  assert.ok(privateCalls < samples.length * workflow.nodes.filter(node => node.type === 'agent').length);
  await api(`/runs/${toCancel.id}/cancel`, { method: 'POST', body: {} });
  passed('运行取消、停止新调用和幂等取消');

  privateCalls = 0;
  const interrupted = await api('/projects/local/runs', {
    method: 'POST', status: 202, body: { ...runBody, connector_id: connector.id },
  });
  for (let i = 0; i < 40 && privateCalls === 0; i += 1) await delay(50);
  assert.ok(privateCalls > 0);
  const callsBeforeRestart = privateCalls;
  await stopService();
  await startService();
  const uncertain = await terminal(interrupted.id);
  assert.equal(uncertain.status, 'failed');
  assert.match(JSON.stringify(uncertain), /outcome_unknown/);
  await delay(700);
  assert.equal(privateCalls, callsBeforeRestart, '重启不得重复发出结果未知的 HTTP 请求');
  passed('外部请求在途重启标记未知，不盲重试');

  const recovered = await api(`/runs/${run.id}`);
  assert.equal(recovered.status, 'completed');
  assert.deepEqual(recovered.manifest, completed.manifest);
  assert.equal((await api(`/datasets/${dataset.id}`)).snapshots[0].hash, snapshot.hash);
  passed('服务重启后数据、快照与报告持久化');

  requestMode = 'model';
  const initialSuites = await api('/projects/local/evaluation-suites');
  assert.ok(initialSuites.some(suite => suite.id === 'rules-v1'));
  await rejects('/projects/local/evaluation-suites', { name: 'bad weights', weights: { nonempty: 0.2 } });
  const modelSuite = await api('/projects/local/evaluation-suites', {
    method: 'POST', status: 201,
    body: { name: '模型评分验收', weights: { nonempty: 0.1, length: 0.1, keyword_coverage: 0.3, model_score: 0.5 },
      length_min: 1, length_max: 600, judge: { connector_id: connector.id, prompt: '按原文事实覆盖评分并提供依据。', score_min: 1, score_max: 5 } },
  });
  assert.ok(modelSuite.hash);
  const modeledRun = await api('/projects/local/runs', { method: 'POST', status: 202, body: { ...runBody, connector_id: connector.id, evaluation_suite_id: modelSuite.id } });
  const modeled = await terminal(modeledRun.id);
  assert.equal(modeled.status, 'completed');
  assert.equal(modeled.evaluation_validity, 'valid');
  assert.ok(modeled.metrics.some(metric => metric.key === 'model_score' && typeof metric.value === 'number'));
  assert.ok(modeled.samples.every(sample => sample.evidence?.call_id && sample.evidence.output.reason));
  assert.equal(modeled.manifest.evaluation_suite.id, modelSuite.id);
  passed('不可变评估套件与模型评分证据');

  const businessBeforeReevaluation = roleCalls.business;
  const judgeBeforeReevaluation = roleCalls.judge;
  const originalReport = await api(`/runs/${run.id}/report`);
  const reevaluationBody = { evaluation_suite_id: modelSuite.id };
  const [reevaluation, repeatedEvaluation] = await Promise.all([1, 2].map(() => api(`/runs/${run.id}/evaluations`, {
    method: 'POST', status: 202, body: reevaluationBody, key: 'reevaluation-once',
  })));
  assert.equal(reevaluation.id, repeatedEvaluation.id);
  const reevaluated = await evaluationTerminal(reevaluation.id);
  assert.equal(reevaluated.status, 'completed');
  assert.equal(reevaluated.evaluation_validity, 'valid');
  assert.equal(roleCalls.business, businessBeforeReevaluation);
  assert.equal(roleCalls.judge - judgeBeforeReevaluation, 6);
  await api(`/runs/${run.id}/evaluations`, { method: 'POST', status: 409, body: { evaluation_suite_id: 'rules-v1' }, key: 'reevaluation-once' });
  assert.deepEqual(await api(`/runs/${run.id}/report`), originalReport);
  assert.equal((await api(`/runs/${run.id}/evaluations`)).length, 1);
  passed('产物重评幂等，不重执行业务且保留原报告');

  requestMode = 'invalid_judge';
  const invalidEvaluation = await api(`/runs/${run.id}/evaluations`, { method: 'POST', status: 202, body: reevaluationBody });
  const invalid = await evaluationTerminal(invalidEvaluation.id);
  assert.equal(invalid.score, null);
  assert.equal(invalid.evaluation_validity, 'unavailable_scoring');
  assert.ok(invalid.samples.every(sample => sample.evaluation_error));
  passed('模型越界评分导致指标不可用');

  requestMode = 'automatic';
  const automaticBaseline = await api('/projects/local/runs', { method: 'POST', status: 202, body: { ...runBody, connector_id: connector.id, evaluation_suite_id: modelSuite.id } });
  const automaticOriginal = await terminal(automaticBaseline.id);
  assert.equal(automaticOriginal.evaluation_validity, 'valid');
  const automaticBody = { mode: 'automatic', baseline_run_id: automaticBaseline.id, optimizer_connector_id: connector.id,
    max_rounds: 2, patience: 2, max_calls: 40, min_improvement: 2 };
  await rejects('/projects/local/optimization-sessions', { ...automaticBody, max_calls: 1 });
  await rejects('/projects/local/optimization-sessions', { ...automaticBody, max_calls: 9 });
  const traceStart = modelRequests.length;
  const automatic = await api('/projects/local/optimization-sessions', { method: 'POST', status: 202, body: automaticBody, key: 'automatic-once' });
  const sameAutomatic = await api('/projects/local/optimization-sessions', { method: 'POST', status: 202, body: automaticBody, key: 'automatic-once' });
  assert.equal(automatic.id, sameAutomatic.id);
  assert.equal(automatic.frozen_manifest, undefined);
  assert.equal(automatic.test_samples, undefined);
  assert.equal(automatic.controller_token, undefined);
  const optimized = await sessionTerminal(automatic.id);
  assert.equal(optimized.status, 'completed');
  assert.equal(optimized.rounds_used, 2);
  assert.equal(optimized.rounds[0].decision, 'selected');
  assert.equal(optimized.rounds[1].decision, 'rejected');
  assert.equal(optimized.calls_used, 14);
  assert.equal(optimized.calls_reserved, 0);
  assert.ok(optimized.calls_used <= optimized.max_calls);
  assert.equal(optimized.final_test_passed, true);
  assert.equal(optimized.decision, 'review_required');
  assert.equal(optimized.automatic_activation, false);
  const trace = modelRequests.slice(traceStart);
  const proposals = trace.filter(request => request.role === 'optimizer');
  assert.equal(proposals.length, 2);
  for (const proposal of proposals) assert.deepEqual(proposal.input.feedback.map(sample => sample.sample_id).sort(), ['smoke-1', 'smoke-2']);
  const lastProposal = trace.findLastIndex(request => request.operation === 'propose_prompt');
  assert.ok(trace.slice(0, lastProposal).every(request => !['smoke-5', 'smoke-6'].includes(request.sample_id)));
  const holdout = await api(`/runs/${optimized.final_test_run_id}`);
  assert.ok(holdout.samples.every(sample => sample.split === 'test'));
  assert.equal(holdout.sample_scope, 'test_only');
  assert.equal((await api('/projects/local/runs')).find(item => item.id === holdout.id).sample_scope, 'test_only');
  assert.equal((await api('/projects/local/prompts')).find(item => item.id === prompt.id).current_version_id, baselineVersion.id);
  passed('自动多轮生成、评分调用预算、数据隔离与独立测试');

  requestMode = 'slow_proposal';
  const proposalsBeforeCancel = roleCalls.proposer;
  const businessBeforeCancel = roleCalls.business;
  const cancelAutomatic = await api('/projects/local/optimization-sessions', { method: 'POST', status: 202, body: automaticBody });
  for (let i = 0; i < 40 && roleCalls.proposer === proposalsBeforeCancel; i += 1) await delay(50);
  await api(`/optimization-sessions/${cancelAutomatic.id}/cancel`, { method: 'POST', body: {} });
  let stopped;
  for (let i = 0; i < 40; i += 1) {
    stopped = await api(`/optimization-sessions/${cancelAutomatic.id}`);
    if (stopped.calls_reserved === 0) break;
    await delay(50);
  }
  assert.equal(stopped.status, 'cancelled');
  assert.equal(stopped.calls_used, 1);
  assert.equal(stopped.calls_reserved, 0);
  assert.equal(roleCalls.business, businessBeforeCancel);
  passed('生成期间取消停止业务调用并结算生成调用次数');

  const proposalsBeforeRestart = roleCalls.proposer;
  const interruptedAutomatic = await api('/projects/local/optimization-sessions', { method: 'POST', status: 202, body: automaticBody });
  for (let i = 0; i < 40 && roleCalls.proposer === proposalsBeforeRestart; i += 1) await delay(50);
  await stopService();
  const sentProposals = roleCalls.proposer;
  await startService();
  const recoveredAutomatic = await sessionTerminal(interruptedAutomatic.id);
  assert.equal(recoveredAutomatic.status, 'failed');
  assert.equal(recoveredAutomatic.stop_reason, 'outcome_unknown');
  assert.equal(roleCalls.proposer, sentProposals);
  passed('候选生成在途重启不重复发送');

  const documentDataset = await api('/projects/local/dataset-imports', { method: 'POST', status: 201, body: {
    name: '文档导入验收', split: 'validation', documents: [
      { name: 'article.md', content_base64: Buffer.from('# 文章\n\nHTTP 请求串联正文。', 'utf8').toString('base64') },
      { name: 'article.txt', content_base64: Buffer.from('\uFEFF独立文本正文。', 'utf8').toString('base64') },
    ],
  } });
  const documents = await api(`/datasets/${documentDataset.id}`);
  assert.equal(documents.samples.length, 2);
  assert.ok(documents.samples.every(sample => sample.split === 'validation' && Object.keys(sample.target).length === 0));
  assert.ok(documents.samples.every(sample => sample.input.article && sample.metadata.original_filename));
  await rejects('/projects/local/dataset-imports', { name: '文档整批拒绝', documents: [
    { name: 'valid.txt', content_base64: Buffer.from('有效正文').toString('base64') },
    { name: 'broken.doc', content_base64: Buffer.from('这不是Word二进制').toString('base64') },
  ] });
  passed('Markdown/TXT 导入、来源信息、无参考答案与损坏 Word 整批拒绝');

  const httpNode = { id: 'create', type: 'http', method: 'POST', url: `http://127.0.0.1:${fixturePort}/request-echo`,
    body: { article: '{{sample.input.article}}' }, headers: { 'Content-Type': 'application/json' }, timeout_ms: 5000 };
  const debug = await api('/projects/local/http-requests/test', { method: 'POST', body: {
    node: httpNode, sample_input: { article: '单请求调试' },
  } });
  assert.equal(debug.error, null);
  assert.equal(debug.response.status, 200);
  assert.equal(debug.response.headers['x-fixture'], 'http-chain');
  assert.equal(debug.output.body.received.article, '单请求调试');
  passed('HTTP 请求调试返回状态、响应头和正文');

  const workflowCount = (await api('/projects/local/workflows')).length;
  await rejects('/projects/local/workflows', { name: '无效工作流', nodes: [], edges: [], output_node: 'missing' });
  assert.equal((await api('/projects/local/workflows')).length, workflowCount);
  await api('/projects/other/workflows', { method: 'POST', status: 404, body: { name: '隔离校验' } });
  const httpCollection = await api('/projects/local/workflows', { method: 'POST', status: 201, body: {
    name: 'HTTP 请求串联验收',
    nodes: [httpNode,
      { id: 'transform', type: 'script', operation: 'rhai', input_from: 'create', code: 'let article = sample.input.article; article.trim(); #{ id: input.body.id, article: article }' },
      { id: 'update', type: 'http', method: 'PUT', url: `http://127.0.0.1:${fixturePort}/request-echo`,
        input_from: 'transform', query: { id: '{{input.id}}' }, body: '{{input}}', response_path: 'body.received' },
    ], edges: [['create', 'transform'], ['transform', 'update']], output_node: 'update',
  } });
  const httpWorkflow = httpCollection.versions[0];
  const documentSnapshot = await api(`/datasets/${documentDataset.id}/snapshots`, { method: 'POST', status: 201, body: {} });
  const httpBefore = httpRequests.length;
  const modelBeforeHttp = modelRequests.length;
  const httpRun = await api('/projects/local/runs', { method: 'POST', status: 202, body: {
    snapshot_id: documentSnapshot.id, workflow_version_id: httpWorkflow.id, kind: 'diagnostic',
  } });
  const chained = await terminal(httpRun.id);
  assert.equal(chained.status, 'completed');
  assert.equal(chained.succeeded, 2, JSON.stringify(chained));
  assert.equal(chained.failed, 0);
  assert.equal(httpRequests.length - httpBefore, 4);
  assert.equal(modelRequests.length, modelBeforeHttp);
  assert.equal(chained.score, null);
  assert.ok(chained.samples.every(sample => sample.output.id === 42 && sample.output.article === sample.input.article));
  assert.ok(chained.samples.every(sample => sample.nodes.length === 3));
  passed('POST → 独立 Rhai 脚本 → PUT 串联，保留类型且不需模型连接器');

  const frozenHttpReport = await api(`/runs/${httpRun.id}/report`);
  await api(`/workflows/${httpCollection.id}/versions`, { method: 'POST', status: 201, body: {
    nodes: [{ id: 'replacement', type: 'script', operation: 'clean_text' }], edges: [], output_node: 'replacement',
  } });
  assert.deepEqual(await api(`/runs/${httpRun.id}/report`), frozenHttpReport);
  const forbiddenSession = await api('/projects/local/optimization-sessions', { method: 'POST', status: 422, body: {
    ...automaticBody, baseline_run_id: httpRun.id,
  } });
  assert.equal(forbiddenSession.error.code, 'workflow_not_optimizable');
  passed('HTTP 流程历史冻结，禁止优化会话隐含重放外部操作');

  process.stdout.write(`\n${checks} 项端到端验收通过。\n`);
  if (process.argv.includes('--preview')) {
    requestMode = 'automatic';
    process.stdout.write(`PREVIEW_URL=http://127.0.0.1:${port}\nMOCK_AGENT_URL=http://127.0.0.1:${fixturePort}/agent\n按 Ctrl+C 结束预览并清理测试数据。\n`);
    await new Promise(resolve => process.once('SIGINT', resolve));
  }
} catch (error) {
  process.stderr.write(`${error.stack ?? error}\n${logs.slice(-5000)}\n`);
  process.exitCode = 1;
} finally {
  await stopService();
  fixtureServer.closeAllConnections();
  await new Promise(resolve => fixtureServer.close(resolve));
  const cleanupTarget = path.resolve(dataDir);
  assert.equal(path.dirname(cleanupTarget), path.resolve(tmpdir()));
  assert.ok(path.basename(cleanupTarget).startsWith('harness-smoke-'));
  await rm(cleanupTarget, { recursive: true, force: true });
}
