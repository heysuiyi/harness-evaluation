import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { cp, mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const fixtureDir = await mkdtemp(path.join(tmpdir(), 'harness-style-browser-'));
const staticDir = path.join(fixtureDir, 'static');
const dataDir = path.join(fixtureDir, 'data');
let service;
let logs = '';
const pending = new Set();
let releaseSlow = false;
const mock = createServer(async (req, res) => {
  let raw = '';
  for await (const part of req) raw += part;
  const body = JSON.parse(raw || '{}');
  if (req.url === '/slow' && !releaseSlow) {
    // Hold until the fixture explicitly cancels/stops; no real model calls.
    pending.add(res);
    res.on('close', () => pending.delete(res));
    return;
  }
  const failure = req.url === '/failed' || (req.url === '/mixed' && body.sample_id === 'style-2');
  res.writeHead(failure ? 422 : 200, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify(failure ? { error: '隔离样式验收：本地失败替身' } : { output: '本地替身输出。', model_called: false, fixture: true }));
});
async function listen(server) {
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  return server.address().port;
}
const mockPort = await listen(mock);
const reserve = createServer();
const port = await listen(reserve);
await new Promise(resolve => reserve.close(resolve));
const origin = `http://127.0.0.1:${port}`;
async function refreshStatic() {
  await cp(path.join(root, 'frontend/dist'), staticDir, { recursive: true });
  const html = await readFile(path.join(root, 'frontend/dist/index.html'), 'utf8');
  const probe = await readFile(path.join(root, 'scripts/style-browser-probe.js'), 'utf8');
  await writeFile(path.join(staticDir, 'index.html'), html.replace('<head>', `<head><script>${probe}</script>`));
}
async function api(route, body) {
  const res = await fetch(`${origin}/api/v1${route}`, {
    method: body === undefined ? 'GET' : 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const value = await res.json();
  assert.ok(res.ok, `${route}: ${res.status} ${JSON.stringify(value)}`);
  return value;
}
async function terminal(id) {
  for (let i = 0; i < 200; i++) {
    const value = await api(`${groupPath}/runs/${id}`);
    if (['completed', 'failed', 'cancelled'].includes(value.status)) return value;
    await delay(50);
  }
  throw new Error(`Run ${id} did not finish`);
}
async function stop() {
  for (const res of pending) res.destroy();
  mock.closeAllConnections();
  mock.close();
  if (service && service.exitCode === null) {
    const exited = new Promise(resolve => service.once('exit', resolve));
    service.kill();
    await exited;
  }
}
let groupPath;
try {
  await mkdir(dataDir);
  await refreshStatic();
  const binary = path.join(fixtureDir, 'harness-evaluation.exe');
  await cp(path.join(root, 'backend/target/debug/harness-evaluation.exe'), binary);
  service = spawn(binary, [], {
    cwd: root, windowsHide: true,
    env: { ...process.env, HARNESS_BIND: `127.0.0.1:${port}`, HARNESS_DATA_DIR: dataDir, HARNESS_STATIC_DIR: staticDir, RUST_LOG: 'warn' },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  service.stdout.on('data', b => { logs += b; });
  service.stderr.on('data', b => { logs += b; });
  service.on('error', e => { logs += e.message; });
  for (let i = 0; i < 100; i++) {
    try { await api('/health'); break; } catch { if (service.exitCode !== null) throw Error(logs); await delay(100); }
  }
  const group = await api('/experiment-groups', { name: '隔离样式验收' });
  groupPath = `/experiment-groups/${group.id}`;
  const dataset = await api(`${groupPath}/datasets/${group.dataset_id}`);
  const samples = ['optimization', 'validation', 'test'].map((split, i) => ({ id: `style-${i + 1}`, input: { article: `隔离样式样本 ${i + 1}，仅验证本地界面。` }, split, group_key: `style-source-${i + 1}` }));
  await api(`${groupPath}/datasets/${group.dataset_id}/imports`, { expected_revision: dataset.revision, jsonl: samples.map(s => JSON.stringify(s)).join('\n') });
  const snapshot = await api(`${groupPath}/datasets/${group.dataset_id}/snapshots`, {});
  const prompt = await api(`${groupPath}/prompts`, { name: '样式验收提示词', content: '任务：提取关键事实。\n输入：{{article}}\n保留原始术语。\n仅输出文本。', change_reason: '本地样式验收初始版本' });
  const candidate = await api(`${groupPath}/prompts/${prompt.id}/versions`, { content: '任务：提取可核实事实。\n输入：{{article}}\n保留原始术语。\n禁止增加无依据结论。\n仅输出文本。', parent_id: prompt.current_version_id, change_reason: '本地差异颜色验收' });
  const workflow = await api(`${groupPath}/workflows`, { name: '样式验收流程', nodes: [{ id: 'generate', name: '本地替身', type: 'agent', operation: 'summary' }], edges: [], output_node: 'generate' });
  const connectors = await api('/projects/local/connectors');
  const replay = connectors.find(c => c.type === 'replay');
  const runBody = { snapshot_id: snapshot.id, workflow_version_id: workflow.versions[0].id, prompt_version_id: prompt.current_version_id, connector_id: replay.id, kind: 'diagnostic' };
  const runs = {};
  runs.replay = await terminal((await api(`${groupPath}/runs`, runBody)).id);
  const local = {};
  for (const mode of ['mixed', 'failed', 'slow']) local[mode] = await api('/projects/local/connectors', { name: `样式验收本地替身-${mode}`, type: 'private_http', endpoint: `http://127.0.0.1:${mockPort}/${mode}`, response_path: 'output', timeout_ms: 60000 });
  for (const mode of ['mixed', 'failed']) runs[mode] = await terminal((await api(`${groupPath}/runs`, { ...runBody, connector_id: local[mode].id })).id);
  const cancelled = await api(`${groupPath}/runs`, { ...runBody, connector_id: local.slow.id });
  await delay(150);
  await api(`${groupPath}/runs/${cancelled.id}/cancel`, {});
  releaseSlow = true;
  for (const res of pending) res.end(JSON.stringify({ output: '本地取消验收', model_called: false, fixture: true }));
  runs.cancelled = await terminal(cancelled.id);
  releaseSlow = false;
  assert.equal(runs.replay.succeeded, 3);
  assert.equal(runs.mixed.succeeded, 2);
  assert.equal(runs.mixed.failed, 1);
  assert.equal(runs.failed.failed, 3);
  assert.equal(runs.cancelled.status, 'cancelled');
  const frozen = await api(`${groupPath}/runs/${runs.replay.id}/report`);
  await api(`${groupPath}/prompts/${prompt.id}/activations`, { version_id: candidate.id, expected_current_version_id: prompt.current_version_id, reason: '隔离测试：冻结运行与当前版本分离' });
  assert.deepEqual(await api(`${groupPath}/runs/${runs.replay.id}/report`), frozen);
  const manifest = { origin, fixtureDir, groupPath, group, prompt, candidate, runs: Object.fromEntries(Object.entries(runs).map(([k, v]) => [k, { id: v.id, status: v.status, succeeded: v.succeeded, failed: v.failed, evaluation_validity: v.evaluation_validity }])), urls: { prompts: `${origin}/settings/prompts`, runs: `${origin}/settings/runs` } };
  await writeFile(path.join(fixtureDir, 'manifest.json'), JSON.stringify(manifest, null, 2));
  console.log(JSON.stringify(manifest, null, 2));
  console.log('Commands: refresh, running, release, verify, stop');
  for await (const line of createInterface({ input: process.stdin })) {
    if (line.trim() === 'stop') break;
    try {
      if (line.trim() === 'refresh') { await refreshStatic(); console.log('Static copy refreshed'); }
      if (line.trim() === 'running') { releaseSlow = false; const run = await api(`${groupPath}/runs`, { ...runBody, connector_id: local.slow.id }); console.log(JSON.stringify({ running: run.id, url: `${origin}/runs/${run.id}` })); }
      if (line.trim() === 'release') { releaseSlow = true; for (const res of pending) res.end(JSON.stringify({ output: '本地替身完成', model_called: false, fixture: true })); console.log('Held local responses released'); }
      if (line.trim() === 'verify') { assert.deepEqual(await api(`${groupPath}/runs/${runs.replay.id}/report`), frozen); console.log('Frozen replay report unchanged'); }
    } catch (error) { console.error(error); }
  }
} finally {
  await stop();
  process.stdin.pause();
  process.stdin.unref?.();
}
