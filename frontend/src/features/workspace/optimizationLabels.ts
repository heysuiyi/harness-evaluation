export const operatorNames: Record<string, string> = {
  local_repair: "证据修订",
  few_shot: "示例选择",
  compress: "删减与冲突修复",
};

export const stageNames: Record<string, string> = {
  profiling: "检查数据",
  rubric_ready: "标准已就绪",
  initializing: "生成初始提示词",
  baselining: "测量原始效果",
  proposing: "生成候选提示词",
  screening: "筛选候选",
  validating: "验证候选",
  deciding: "比较结果",
  final_test: "独立测试",
  final_testing: "独立测试",
  completed: "执行完成",
  stopped: "执行结束",
};

export const executionNames: Record<string, string> = {
  created: "准备中", validating: "检查中", queued: "排队中", running: "执行中",
  evaluating: "评分中", cancelling: "停止中", cancelled: "已停止", stopped: "已停止",
  completed: "执行完成", failed: "执行失败", waiting_auth: "等待登录", outcome_unknown: "结果未知",
};

export const decisionNames: Record<string, string> = {
  review_required: "可复核", inconclusive: "证据不足", rejected: "未发现改善",
  invalid: "比较无效", no_improvement: "未发现改善", unchanged: "未发现改善",
};
