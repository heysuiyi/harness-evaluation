import type { Optimization } from "../../api/types";

export interface WorkspaceDraft {
  dataset_id: string;
  snapshot_id: string;
  dataset_revision: number;
  objective: string;
  evaluation_suite_id: string;
  initial_prompt_version_id: string;
  initial_prompt_text: string;
  standards_confirmed: boolean;
  session_id: string;
  quality_draft?: {
    mode: "new" | "existing";
    name: string;
    withLength: boolean;
    minLength: number;
    maxLength: number;
    withReference: boolean;
    referencePointer: string;
    withSemantic: boolean;
    rubric: string;
    judgeId: string;
  };
}
export interface WorkspaceSettings {
  target_connector_id: string;
  optimizer_connector_id: string;
  strategy_mode: "auto" | "fixed";
  operators: string[];
  max_candidates: number;
  max_rounds: number;
  patience: number;
  max_calls: number;
  min_improvement: number;
  max_dimension_regression: number;
  validation_repeats: number;
  test_repeats: number;
}
export interface WorkspaceRecord {
  revision: number;
  draft: WorkspaceDraft;
  settings: WorkspaceSettings;
}
export const emptyDraft: WorkspaceDraft = {
  dataset_id: "", snapshot_id: "", dataset_revision: 0, objective: "",
  evaluation_suite_id: "", initial_prompt_version_id: "", initial_prompt_text: "",
  standards_confirmed: false, session_id: "",
};
export const defaultSettings: WorkspaceSettings = {
  target_connector_id: "", optimizer_connector_id: "", strategy_mode: "auto",
  operators: ["local_repair", "few_shot", "compress"], max_candidates: 3,
  max_rounds: 3, patience: 2, max_calls: 1000, min_improvement: 2,
  max_dimension_regression: 0, validation_repeats: 2, test_repeats: 3,
};
export function normalizeWorkspace(value: Partial<WorkspaceRecord>): WorkspaceRecord {
  return {
    revision: value.revision ?? 0,
    draft: { ...emptyDraft, ...value.draft },
    settings: { ...defaultSettings, ...value.settings },
  };
}
export function patchDraft(draft: WorkspaceDraft, patch: Partial<WorkspaceDraft>): WorkspaceDraft {
  if ("dataset_id" in patch && patch.dataset_id !== draft.dataset_id) {
    patch = { snapshot_id: "", dataset_revision: 0, ...patch };
  }
  const changesBasis = ([
    "dataset_id", "snapshot_id", "dataset_revision", "objective", "evaluation_suite_id",
    "initial_prompt_version_id", "initial_prompt_text", "quality_draft",
  ] as const).some(key => key in patch &&
    JSON.stringify(patch[key], sortedObject) !== JSON.stringify(draft[key], sortedObject));
  return {
    ...draft, ...patch,
    standards_confirmed: patch.standards_confirmed ??
      (changesBasis ? false : draft.standards_confirmed),
  };
}
export function workspacePayload(value: WorkspaceRecord) {
  return JSON.stringify({ draft: value.draft, settings: value.settings }, sortedObject);
}
export function draftFingerprint(draft: WorkspaceDraft) {
  return JSON.stringify(draft, sortedObject);
}
export function sessionMatchesDraft(session: Optimization | null | undefined, draft: WorkspaceDraft): boolean {
  if (!session || session.entry_mode !== "task" || !draft.standards_confirmed || !draft.snapshot_id) return false;
  const originalId = (session as Optimization & { original_version_id?: string | null }).original_version_id;
  const seedMatches = draft.initial_prompt_version_id
    ? originalId === draft.initial_prompt_version_id
    : session.budget?.preparation === 1;
  return seedMatches && session.analysis?.dataset_snapshot_id === draft.snapshot_id &&
    session.task_contract?.evaluation_suite_id === draft.evaluation_suite_id &&
    (session.objective || session.task_contract?.objective) === draft.objective.trim();
}
function sortedObject(_: string, item: unknown): unknown {
  return item && typeof item === "object" && !Array.isArray(item)
    ? Object.fromEntries(Object.entries(item).sort(([a], [b]) => a.localeCompare(b)))
    : item;
}
