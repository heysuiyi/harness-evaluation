import { stringify } from "../api/client";
import type { ScoringEvidence } from "../api/types";

export function JudgeEvidence({
  evidence,
}: {
  evidence?: ScoringEvidence | null;
}) {
  return evidence ? (
    <div className="artifact-block">
      <h3>评分证据</h3>
      <pre>{stringify(evidence.output)}</pre>
      <details>
        <summary>调用记录</summary>
        <pre className="json-view">{stringify(evidence)}</pre>
      </details>
    </div>
  ) : null;
}
