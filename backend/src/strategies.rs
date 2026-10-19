use crate::{AppError, Result, hash, validation};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) fn normalize(body: &Value) -> Result<Value> {
    if !body.is_null() && !body.is_object() {
        return Err(AppError::bad("invalid_strategy", "策略须为对象"));
    }
    let mode = body["mode"].as_str().unwrap_or("auto");
    if !["auto", "fixed"].contains(&mode) {
        return Err(AppError::bad(
            "invalid_strategy",
            "策略模式须为 auto 或 fixed",
        ));
    }
    let operators =
        body.get("operators")
            .cloned()
            .unwrap_or(json!(["local_repair", "few_shot", "compress"]));
    let Some(items) = operators
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 3)
    else {
        return Err(AppError::bad("invalid_strategy", "请选择 1 至 3 种策略"));
    };
    let mut seen = BTreeSet::new();
    for op in items {
        let name = op.as_str().unwrap_or("");
        if !["local_repair", "few_shot", "compress"].contains(&name) || !seen.insert(name) {
            return Err(AppError::bad("invalid_strategy", "策略名称无效或重复"));
        }
    }
    if mode == "fixed" && items.len() != 1 {
        return Err(AppError::bad("invalid_strategy", "固定模式须选择一种策略"));
    }
    let count = body
        .get("max_candidates")
        .map(Value::as_u64)
        .unwrap_or(Some(3))
        .filter(|n| (1..=3).contains(n))
        .ok_or_else(|| AppError::bad("invalid_candidates", "每轮候选数须为 1–3"))?;
    let mut strategy = json!({"schema_version":1,"mode":mode,"operators":operators,"max_candidates":count,"screening_sizes":[6,18],"router_version":"rules-v1"});
    strategy["hash"] = json!(hash(&strategy));
    Ok(strategy)
}

pub(crate) fn route(
    strategy: &Value,
    rounds: &[Value],
    feedback: &[Value],
) -> (&'static str, &'static str) {
    let allowed = |op: &str| {
        strategy["operators"]
            .as_array()
            .is_some_and(|ops| ops.iter().any(|v| v == op))
    };
    if strategy["mode"] == "fixed" {
        return match strategy["operators"][0].as_str().unwrap_or("") {
            "few_shot" => ("few_shot", "固定示例选择"),
            "compress" => ("compress", "固定删减"),
            _ => ("local_repair", "固定局部修订"),
        };
    }
    let hard_failure = feedback
        .iter()
        .any(|s| s["hard_gate_passed"] == false || s["status"] == "failed");
    let last = rounds.last().and_then(|r| r["strategy"].as_str());
    if hard_failure && allowed("local_repair") && last != Some("local_repair") {
        return ("local_repair", "优化集存在硬性失败");
    }
    // Only optimization evidence participates in routing; held-out decisions are not features.
    let stalled = rounds
        .last()
        .is_some_and(|r| r["optimization_improvement"].as_f64().unwrap_or(0.0) <= 0.0);
    if stalled {
        for op in ["few_shot", "compress", "local_repair"] {
            if allowed(op) && last != Some(op) {
                return (op, "优化集改善停滞，切换算子");
            }
        }
    }
    for op in ["local_repair", "few_shot", "compress"] {
        if allowed(op) {
            return (op, "按优化集错误修订");
        }
    }
    unreachable!()
}

pub(crate) fn instruction(operator: &str) -> &'static str {
    match operator {
        "few_shot" => {
            "选择 1 至 3 个来自 example_catalog 的代表性示例 ID，返回 example_ids。示例由系统按来源组排除后插入，禁止把示例输入或答案复制进 content。可保持正文不变。"
        }
        "compress" => {
            "删除冗余、重复或矛盾表达，保留所有变量与业务约束；content 必须比父版本更短，不添加示例。"
        }
        _ => "针对优化集反馈中最主要的一类错误局部修订正文，保留全部变量与业务约束，不添加示例。",
    }
}

pub(crate) fn validate_proposal(
    proposal: &Value,
    parent: &Value,
    operator: &str,
    samples: &[Value],
) -> Result<Value> {
    let content = validation::required(proposal, "content")?;
    let reason = validation::required(proposal, "change_reason")?;
    if reason.len() > 10_000 {
        return Err(AppError::bad("invalid_candidate", "修改依据过长"));
    }
    let allowed = [
        "content",
        "change_reason",
        "hypothesis",
        "error_ids",
        "example_ids",
    ];
    if proposal
        .as_object()
        .is_none_or(|p| p.keys().any(|k| !allowed.contains(&k.as_str())))
    {
        return Err(AppError::bad(
            "invalid_candidate",
            "候选包含不允许修改的字段",
        ));
    }
    let variables: BTreeSet<_> = validation::variables(content)?.into_iter().collect();
    let required: BTreeSet<_> = validation::variables(parent["content"].as_str().unwrap_or(""))?
        .into_iter()
        .collect();
    if variables != required {
        return Err(AppError::bad("invalid_candidate", "模板变量集合发生变化"));
    }
    if operator == "compress"
        && content.chars().count() >= parent["content"].as_str().unwrap_or("").chars().count()
    {
        return Err(AppError::bad("invalid_candidate", "删减策略必须缩短提示词"));
    }
    let mut examples = parent.get("examples").cloned().unwrap_or(json!([]));
    if operator == "few_shot" {
        if content != parent["content"].as_str().unwrap_or("") {
            return Err(AppError::bad(
                "invalid_examples",
                "示例选择只允许修改示例集合，正文须保持一致",
            ));
        }
        let ids = proposal["example_ids"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 3)
            .ok_or_else(|| {
                AppError::bad("invalid_examples", "示例策略须选择 1 至 3 个优化集样本")
            })?;
        let mut seen = BTreeSet::new();
        let mut selected = Vec::new();
        for id in ids {
            let key = id
                .as_str()
                .ok_or_else(|| AppError::bad("invalid_examples", "示例 ID 须为字符串"))?;
            if !seen.insert(key) {
                return Err(AppError::bad("invalid_examples", "示例重复"));
            }
            let source = samples
                .iter()
                .find(|s| s["id"] == key && s["split"] == "optimization")
                .ok_or_else(|| AppError::bad("invalid_examples", "示例不属于优化集"))?;
            selected.push(json!({"sample_id":source["id"],"group_key":source["group_key"],"input":source["input"],"reference":source["target"]}));
        }
        examples = json!(selected);
    } else if proposal
        .get("example_ids")
        .is_some_and(|v| v.as_array().is_none_or(|v| !v.is_empty()))
    {
        return Err(AppError::bad("invalid_examples", "当前策略不可修改示例"));
    }
    if content == parent["content"].as_str().unwrap_or("")
        && examples == parent.get("examples").cloned().unwrap_or(json!([]))
    {
        return Err(AppError::bad("unchanged_candidate", "候选没有变化"));
    }
    Ok(
        json!({"content":content,"change_reason":reason,"parent_id":parent["id"],"examples":examples,
        "blocks":[{"id":"main","content":content,"editable":true}],
        "patch":{"parent_version_id":parent["id"],"operator":operator,"edits":[{"op":"replace","block_id":"main"}],"hypothesis":proposal.get("hypothesis").unwrap_or(&proposal["change_reason"]),"error_ids":proposal.get("error_ids").cloned().unwrap_or(json!([]))}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proposals_cannot_change_contract_or_select_holdouts() {
        let parent = json!({"id":"p","content":"long {{input}}"});
        assert!(
            validate_proposal(
                &json!({"content":"new {{input}}","change_reason":"x","budget":999}),
                &parent,
                "local_repair",
                &[]
            )
            .is_err()
        );
        assert!(
            validate_proposal(
                &json!({"content":"long {{input}}","change_reason":"x","example_ids":["t"]}),
                &parent,
                "few_shot",
                &[json!({"id":"t","split":"test"})]
            )
            .is_err()
        );
        assert!(
            validate_proposal(
                &json!({"content":"longer {{input}}","change_reason":"x"}),
                &parent,
                "compress",
                &[]
            )
            .is_err()
        );
    }
}
