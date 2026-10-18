export type Split = "optimization" | "validation" | "test";
export interface Sample {
  id: string;
  input: Record<string, unknown>;
  target: Record<string, unknown>;
  split: Split;
  group_key: string;
  metadata: Record<string, unknown>;
}
export interface Snapshot {
  id: string;
  dataset_id: string;
  sample_count: number;
  hash: string;
  created_at: string;
}
export interface Dataset {
  id: string;
  name: string;
  sample_count: number;
  created_at: string;
}
export interface DatasetDetail extends Dataset {
  samples: Sample[];
  snapshots: Snapshot[];
}
export interface PromptVersion {
  id: string;
  number: number;
  content: string;
  parent_id: string | null;
  created_at: string;
  change_reason: string;
}
export interface Prompt {
  id: string;
  name: string;
  current_version_id: string;
  versions: PromptVersion[];
}
export interface WorkflowNode {
  id: string;
  type: "script" | "agent" | "http";
  operation?: "clean_text" | "outline" | "summary" | "validate" | "rhai";
  prompt_id?: string;
  input_from?: string;
  code?: string;
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD";
  url?: string;
  query?: Record<string, string>;
  headers?: Record<string, string>;
  body?: unknown;
  response_path?: string;
  timeout_ms?: number;
  secret_env?: string;
  max_attempts?: number;
}
export interface HttpRequestTest {
  output: unknown;
  response: {
    status: number;
    headers: Record<string, string>;
    body: unknown;
  } | null;
  duration_ms: number;
  error: string | null;
}
export interface WorkflowVersion {
  id: string;
  number: number;
  nodes: WorkflowNode[];
  edges: [string, string][];
  output_node: string;
  hash: string;
  created_at: string;
}
export interface Workflow {
  id: string;
  name: string;
  versions: WorkflowVersion[];
}
export interface Connector {
  id: string;
  name: string;
  type: "replay" | "private_http" | "openai_oauth";
  endpoint?: string;
  response_path?: string;
  timeout_ms?: number;
  secret_env?: string;
  account_id?: string;
  model?: string;
  accepts_prompt: boolean;
}
export interface OpenAiOAuthState {
  status: "disconnected" | "connected" | "pending" | "error";
  error?: string | null;
  account: { id: string; email?: string | null; scopes?: string[] } | null;
  login: {
    id: string;
    status: string;
    error?: string | null;
    expires_at?: string | null;
  } | null;
}
export interface OpenAiOAuthLogin {
  login_id: string;
  auth_url: string;
  status: string;
  expires_at?: string | null;
}
export interface OpenAiModel {
  id: string;
  display_name: string;
}
export interface EvaluationSuite {
  id: string;
  version_id: string;
  version: number;
  name: string;
  weights: Record<string, number>;
  length_range: [number, number];
  judge?: {
    connector_id: string;
    connector: Connector;
    prompt: string;
    score_min: number;
    score_max: number;
  } | null;
  hash: string;
  created_at: string;
}
export type RunStatus =
  | "queued"
  | "running"
  | "evaluating"
  | "completed"
  | "failed"
  | "cancelling"
  | "cancelled";
export interface Run {
  id: string;
  prompt_optimizable?: boolean;
  kind: string;
  sample_scope?: string;
  status: RunStatus;
  snapshot_id: string;
  workflow_version_id: string;
  prompt_version_id: string | null;
  connector_id: string | null;
  created_at: string;
  finished_at: string | null;
  total: number;
  processed: number;
  succeeded: number;
  failed: number;
  score: number | null;
  cost: number | null;
  revision: number;
  event_cursor: number;
  evaluation_validity?: string;
}
export interface NodeRun {
  node_id: string;
  status: string;
  output: unknown;
  error: string | null;
  duration_ms: number;
  attempts: unknown[];
}
export interface Metric {
  key: string;
  value: number | null;
  numerator: number;
  denominator: number;
  missing_count: number;
}
export interface ScoringEvidence {
  call_id: string;
  raw: unknown;
  output: { score: number; reason: string; evidence: string[] };
  prompt: string;
}
export interface SampleRun {
  sample_id: string;
  split: Split;
  status: string;
  nodes: NodeRun[];
  output: unknown;
  input: unknown;
  target: unknown;
  score: number | null;
  metrics: Metric[];
  error: string | null;
  evidence?: ScoringEvidence | null;
  evaluation_error?: string | null;
}
export interface Evaluation {
  id: string;
  source_run_id: string;
  status: RunStatus;
  suite: EvaluationSuite;
  samples: EvaluationSample[];
  metrics: Metric[];
  score: number | null;
  evaluation_validity: string;
  created_at: string;
  finished_at?: string | null;
  error?: string | null;
  source_manifest_hash: string;
  output_hash: string;
  total: number;
  processed: number;
  succeeded: number;
  failed: number;
  split_metrics?: Partial<
    Record<Split, { sample_count: number; score: number | null }>
  >;
}
export interface EvaluationSample {
  sample_id: string;
  split: Split;
  group_key: string;
  input: unknown;
  target: unknown;
  output: unknown;
  execution_status: "succeeded" | "failed";
  status: "pending" | "succeeded" | "failed";
  metrics: Metric[];
  score: number | null;
  evaluation_error: string | null;
  evidence: ScoringEvidence | null;
}
export interface RunDetail extends Run {
  samples: SampleRun[];
  metrics: Metric[];
  manifest: Record<string, unknown>;
  error?: string | null;
}
export interface RunEvent {
  id: number | string;
  run_id: string;
  revision: number;
  status: RunStatus;
  processed: number;
  total: number;
  succeeded: number;
  failed: number;
}
export interface Optimization {
  id: string;
  baseline_run_id: string;
  candidate_version_id: string | null;
  candidate_run_id: string | null;
  status: string;
  max_rounds: number;
  max_calls: number;
  min_improvement: number;
  calls_used: number;
  improvement: number | null;
  decision: string | null;
  decision_reason: string | null;
  created_at: string;
  mode?: "manual_candidate_validation" | "automatic";
  rounds_used?: number;
  calls_reserved?: number;
  incumbent_version_id?: string | null;
  incumbent_run_id?: string | null;
  final_test_run_id?: string | null;
  stop_reason?: string | null;
  rounds?: OptimizationRound[];
  error?: string | null;
  stage?: string;
  independent_test_status?: string;
  review_required?: boolean;
  comparison_split?: Split;
  expected_current_version_id?: string;
  final_test_improvement?: number | null;
  final_test_passed?: boolean | null;
}
export interface OptimizationRound {
  number: number;
  candidate_version_id: string | null;
  candidate_run_id: string | null;
  candidate_score?: number | null;
  incumbent_score?: number | null;
  improvement?: number | null;
  decision?: string | null;
  decision_reason?: string | null;
  status?: string;
  proposal_call_id?: string;
  paired_differences?: {
    sample_id: string;
    group_key: string;
    difference: number;
  }[];
  baseline_paired_differences?: {
    sample_id: string;
    group_key: string;
    difference: number;
  }[];
}
export interface Overview {
  dataset_count: number;
  sample_count: number;
  run_count: number;
  active_runs: number;
  prompt_count: number;
  latest_score: number | null;
  recent_runs: Run[];
}
