// Isolated contract fixtures. These checks make no external model calls.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { copyFile, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const dataDir = await mkdtemp(path.join(tmpdir(), 'harness-task-smoke-'));
const targetDir = path.resolve(root, process.env.CARGO_TARGET_DIR || 'backend/target');
const binary = path.join(targetDir, 'debug', `harness-evaluation${process.platform === 'win32' ? '.exe' : ''}`);
const requests = [];
let service;
let logs = '';
let checks = 0;
const fixtureServer = createServer(async (req, res) => {
  try {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw || '{}');
    requests.push(body);
    let output;
    if (body.operation === 'initialize_prompt') {
      output = { content: 'BASELINE 将输入转换为任务要求的结果。\n{{input}}', change_reason: '离线契约验收初始版本' };
    } else if (body.operation === 'propose_prompt') {
      const parent = body.input.current_prompt;
      const operator = body.input.strategy;
      const proposal = operator === 'few_shot'
        ? { content: parent.content, change_reason: '离线示例选择验收', example_ids: [body.input.example_catalog[0].id] }
        : { content: operator === 'compress' ? 'OPTIMIZED {{input}}' : 'OPTIMIZED 根据输入保留金额与币种，输出完整结果。\n{{input}}', change_reason: '离线局部修改验收', hypothesis: '输出保留输入字段', error_ids: [] };
      output = { candidates: [proposal] };
    } else {
      const improved = String(body.prompt).includes('OPTIMIZED');
      output = body.input.article !== undefined
        ? improved ? body.input.article : '不完整'
        : { amount: body.input.record.amount, currency: improved ? body.input.record.currency : 'USD' };
    }
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ output, fixture: true, model_called: false }));
  } catch (error) {
    res.writeHead(500, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: String(error) }));
  }
});
async function listen(server) {
  await new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  return server.address().port;
}
const fixturePort = await listen(fixtureServer);
const reservation = createServer();
const port = await listen(reservation);
await new Promise(resolve => reservation.close(resolve));
const url = `http://127.0.0.1:${port}`;
async function api(route, { body, status = 200, key, method = body === undefined ? 'GET' : 'POST' } = {}) {
  const response = await fetch(`${url}/api/v1${route}`, {
    method,
    headers: { 'Content-Type': 'application/json', ...(key ? { 'Idempotency-Key': key } : {}) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await response.text();
  assert.equal(response.status, status, `${method} ${route}: ${response.status} ${raw}`);
  return JSON.parse(raw);
}
function passed(label) { checks += 1; process.stdout.write(`PASS ${label}\n`); }
async function terminal(id) {
  for (let i = 0; i < 600; i += 1) {
    const session = await api(`/optimization-sessions/${id}`);
    if (['completed', 'failed', 'cancelled', 'outcome_unknown', 'waiting_auth'].includes(session.status)) return session;
    await delay(100);
  }
  throw new Error(`任务超时 ${id}`);
}
async function prepareDataset(kind) {
  const rows = Array.from({ length: 12 }, (_, index) => {
    const amount = index + 1;
    const article = `凭证 ${kind}-${index}：金额 ${amount} 元人民币。`;
    return { id: `${kind}-${index}`, input: kind === 'text' ? { article } : { record: { amount, currency: 'CNY' }, source: `source-${index}` },
      target: kind === 'text' ? { summary: article } : { expected: { amount, currency: 'CNY' } },
      split: index < 6 ? 'optimization' : index < 9 ? 'validation' : 'test', group_key: `${kind}-group-${index}` };
  });
  const dataset = await api('/projects/local/dataset-imports', { body: { name: `离线验收-${kind}`, jsonl: rows.map(row => JSON.stringify(row)).join('\n') }, status: 201 });
  const snapshot = await api(`/datasets/${dataset.id}/snapshots`, { body: {}, status: 201 });
  const suite = await api('/projects/local/evaluation-suites', { body: {
    name: `离线验收-${kind}`, schema_version: 2,
    metrics: [{ id: 'nonempty', kind: kind === 'text' ? 'nonempty' : 'json_valid', hard_gate: true, weight: 0.2 },
      { id: 'reference', kind: 'exact_match', reference_pointer: kind === 'text' ? '/summary' : '/expected', output_pointer: '', weight: 0.8 }],
  }, status: 201 });
  return { rows, dataset, snapshot, suite };
}
try {
  const previewBinary = path.join(dataDir, path.basename(binary));
  await copyFile(binary, previewBinary);
  service = spawn(previewBinary, [], { cwd: root, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'], env: {
    ...process.env, HARNESS_BIND: `127.0.0.1:${port}`, HARNESS_DATA_DIR: dataDir, HARNESS_STATIC_DIR: path.join(root, 'frontend/dist'), RUST_LOG: 'warn',
  } });
  service.stdout.on('data', chunk => { logs += chunk; });
  service.stderr.on('data', chunk => { logs += chunk; });
  service.on('error', error => { logs += error.message; });
  let ready = false;
  for (let i = 0; i < 100; i += 1) {
    if (service.exitCode !== null) throw new Error(`服务启动失败 ${logs}`);
    try { if ((await fetch(`${url}/api/v1/health`)).ok) { ready = true; break; } } catch { /* Wait for local bind. */ }
    await delay(100);
  }
  assert.ok(ready, `服务未就绪 ${logs}`);
  const connector = await api('/projects/local/connectors', { body: { name: '本地验收模型（离线 fixture）', type: 'private_http', endpoint: `http://127.0.0.1:${fixturePort}/model`, response_path: 'output', pools: ['target', 'optimizer'], timeout_ms: 10000 }, status: 201 });
  const capabilities = await api(`/connectors/${connector.id}/capabilities`);
  assert.equal(capabilities.provider_verified, false);
  passed('隔离数据目录、回环服务及模型能力声明');
  const json = await prepareDataset('json');
  const body = { mode: 'automatic', objective: '保留输入 record 的金额和币种，输出 JSON 对象。', snapshot_id: json.snapshot.id, evaluation_suite_id: json.suite.id,
    initial_prompt_version_id: null, target_connector_id: connector.id, optimizer_connector_id: connector.id,
    strategy: { mode: 'fixed', operators: ['local_repair'], max_candidates: 2 }, max_rounds: 1, max_calls: 200, min_improvement: 1, patience: 1,
    validation_repeats: 2, test_repeats: 2, max_dimension_regression: 0, calibration_status: 'uncalibrated' };
  const before = requests.length;
  const preview = await api('/projects/local/optimization-sessions/preview', { body });
  assert.equal(preview.ready, true);
  assert.equal(requests.length, before);
  assert.deepEqual(preview.counts, { optimization: 6, validation: 3, test: 3 });
  assert.equal(preview.analysis.analysis_method, 'deterministic_rules');
  passed('预检完成输入量化和预算，不发送模型请求');
  const created = await api('/projects/local/optimization-sessions', { body, status: 202, key: 'task-json-cold' });
  const repeat = await api('/projects/local/optimization-sessions', { body, status: 202, key: 'task-json-cold' });
  assert.equal(created.id, repeat.id);
  const jsonResult = await terminal(created.id);
  assert.equal(jsonResult.status, 'completed', JSON.stringify({ error: jsonResult.error, reason: jsonResult.decision_reason }));
  assert.equal(jsonResult.final_test_improvement, 80);
  assert.equal(jsonResult.final_evaluation.total, 3);
  assert.equal(jsonResult.incumbent_optimization.total, 6);
  assert.ok(jsonResult.calls_used <= jsonResult.max_calls);
  assert.equal(jsonResult.final_test_confidence_interval.group_count, 3);
  assert.equal(jsonResult.decision, 'inconclusive');
  const proposals = requests.filter(item => ['initialize_prompt', 'propose_prompt'].includes(item.operation));
  assert.ok(proposals.every(item => !JSON.stringify(item.input).includes('json-9') && !JSON.stringify(item.input).includes('json-6')));
  const generated = requests.filter(item => item.operation === 'generate');
  assert.ok(generated.length > 0 && generated.every(item => !Object.hasOwn(item, 'target') && !JSON.stringify(item.context).includes('expected')));
  const observations = (await api(`/runs/${jsonResult.final_test_run_id}`)).samples;
  assert.equal(new Set(observations.map(item => item.generation_observation_id)).size, 3);
  passed('无初始提示词 JSON 完整闭环、划分隔离、重复观测及预算');
  const text = await prepareDataset('text');
  const seed = await api(`/prompts/${jsonResult.prompt_id}/versions`, { body: { content: 'BASELINE 保留文本全部内容。\n{{input}}', change_reason: '离线文本验收种子', parent_id: jsonResult.original_version_id }, status: 201 });
  const textBody = { ...body, objective: '原样保留输入文章的事实与文字。', snapshot_id: text.snapshot.id, evaluation_suite_id: text.suite.id, initial_prompt_version_id: seed.id };
  const textCreated = await api('/projects/local/optimization-sessions', { body: textBody, status: 202, key: 'task-text-seed' });
  const textResult = await terminal(textCreated.id);
  assert.equal(textResult.status, 'completed', JSON.stringify({ error: textResult.error, reason: textResult.decision_reason }));
  assert.equal(textResult.final_test_improvement, 80);
  passed('有初始提示词的文章任务完整闭环');
  const prompts = await api('/projects/local/prompts');
  const best = prompts.flatMap(item => item.versions).find(item => item.id === textResult.incumbent_version_id);
  assert.ok(best.static_features.characters > 0 && best.blocks.length > 0);
  passed('提示词块、静态量化、补丁已持久化');
  const state = { url, dataDir, servicePid: service.pid, fixtureUrl: `http://127.0.0.1:${fixturePort}/model`, connectorId: connector.id, jsonDataset: json.dataset.id, jsonSnapshot: json.snapshot.id, jsonSuite: json.suite.id, textDataset: text.dataset.id, textSuite: text.suite.id, jsonSession: jsonResult.id, textSession: textResult.id };
  await writeFile(path.join(dataDir, 'preview-state.json'), JSON.stringify(state, null, 2));
  process.stdout.write(`${checks} 项离线契约验收通过；不代表真实模型优化收益。\n`);
  if (process.argv.includes('--preview')) {
    process.stdout.write(`PREVIEW_STATE=${JSON.stringify(state)}\n`);
    await new Promise(resolve => { process.once('SIGINT', resolve); process.once('SIGTERM', resolve); });
  }
} catch (error) {
  process.stderr.write(`${error.stack || error}\n${logs.slice(-4000)}\n`);
  process.exitCode = 1;
} finally {
  if (service?.pid && service.exitCode === null) {
    const exited = new Promise(resolve => service.once('exit', resolve));
    service.kill();
    await exited;
  }
  fixtureServer.closeAllConnections();
  await new Promise(resolve => fixtureServer.close(resolve));
  const target = path.resolve(dataDir);
  assert.equal(path.dirname(target), path.resolve(tmpdir()));
  assert.ok(path.basename(target).startsWith('harness-task-smoke-'));
  await rm(target, { recursive: true, force: true });
}
