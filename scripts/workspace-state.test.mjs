import assert from 'node:assert/strict';
import test from 'node:test';
import { draftFingerprint, normalizeWorkspace, patchDraft, sessionMatchesDraft, workspacePayload } from '../frontend/src/features/workspace/workspaceState.ts';

test('changing dataset clears its frozen pointer and requires standard confirmation', () => {
  const draft = { ...normalizeWorkspace({}).draft, dataset_id: 'a', dataset_revision: 3,
    snapshot_id: 'frozen-a', standards_confirmed: true, session_id: 'history' };
  const next = patchDraft(draft, { dataset_id: 'b' });
  assert.equal(next.snapshot_id, '');
  assert.equal(next.dataset_revision, 0);
  assert.equal(next.standards_confirmed, false);
  assert.equal(next.session_id, 'history');
  assert.equal(draft.snapshot_id, 'frozen-a');
});
test('confirmed dependencies invalidate while operation history does not', () => {
  const draft = { ...normalizeWorkspace({}).draft, standards_confirmed: true };
  for (const patch of [{ snapshot_id: 'new' },
    { dataset_revision: 1 }, { evaluation_suite_id: 'suite' },
    { initial_prompt_text: 'seed' }, { initial_prompt_version_id: 'version' }]) {
    assert.equal(patchDraft(draft, patch).standards_confirmed, false);
  }
  assert.equal(patchDraft(draft, { session_id: 'run' }).standards_confirmed, true);
  assert.equal(patchDraft(draft, { evaluation_suite_id: 'suite', standards_confirmed: true }).standards_confirmed, true);
});
test('server key order and revisions do not turn acknowledged content into unsaved edits', () => {
  const first = normalizeWorkspace({});
  first.draft.quality_draft = { mode: 'new', name: 'quality', withLength: true, minLength: 3,
    maxLength: 30, withReference: false, referencePointer: '/answer', withSemantic: false, rubric: '', judgeId: '' };
  const second = JSON.parse(JSON.stringify(first));
  second.revision = 19;
  second.draft.quality_draft = Object.fromEntries(Object.entries(second.draft.quality_draft).reverse());
  assert.equal(workspacePayload(first), workspacePayload(second));
  assert.equal(draftFingerprint(first.draft), draftFingerprint(second.draft));
  assert.equal(patchDraft({ ...first.draft, standards_confirmed: true },
    { quality_draft: second.draft.quality_draft }).standards_confirmed, true);
  second.draft.quality_draft.minLength = 5;
  assert.notEqual(workspacePayload(first), workspacePayload(second));
  assert.equal(patchDraft({ ...first.draft, standards_confirmed: true },
    { quality_draft: second.draft.quality_draft }).standards_confirmed, false);
});

test('a terminal experiment only represents the confirmed frozen draft that produced it', () => {
  const draft = { ...normalizeWorkspace({}).draft, snapshot_id: 'snapshot-a', initial_prompt_version_id: 'generated-seed',
    evaluation_suite_id: 'suite-a', standards_confirmed: true, session_id: 'history' };
  const session = { id: 'history', entry_mode: 'task', status: 'completed', original_version_id: 'generated-seed',
    analysis: { dataset_snapshot_id: 'snapshot-a' },
    task_contract: { schema_version: 2, evaluation_suite_id: 'suite-a' }, budget: { preparation: 1 } };
  assert.equal(sessionMatchesDraft(session, draft), true);
  for (const patch of [{ snapshot_id: 'snapshot-b' },
    { evaluation_suite_id: 'suite-b' }, { initial_prompt_version_id: 'manual-seed' },
    { standards_confirmed: false }]) {
    assert.equal(sessionMatchesDraft(session, { ...draft, ...patch }), false);
  }
  const seeded = { ...session, original_version_id: 'manual-seed', budget: { preparation: 0 } };
  assert.equal(sessionMatchesDraft(seeded, { ...draft, initial_prompt_version_id: 'manual-seed' }), true);
  assert.equal(sessionMatchesDraft(seeded, draft), false);
  assert.equal(draft.session_id, 'history');
});

test('legacy objectives are removed from current workspace drafts', () => {
 const record = normalizeWorkspace({ draft: { objective: 'old hidden instruction' } });
 assert.equal('objective' in record.draft, false);
 assert.equal(workspacePayload(record).includes('old hidden instruction'), false);
});
