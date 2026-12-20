use std::collections::{HashMap, HashSet};

use neuroute_core::routing::RoutingPolicyView;
use serde_json::Value;

/// Compiled, deterministic directives extracted from a [`RoutingPolicyView`]'s ordered rules.
#[derive(Debug, Default)]
pub(crate) struct CompiledPolicyRules {
    pub provider_priorities: HashMap<String, i32>,
    pub provider_weights: HashMap<String, u32>,
    pub allowed_providers: Option<HashSet<String>>,
    pub excluded_providers: HashSet<String>,
    pub authorized_fallback_models: Vec<String>,
}

impl CompiledPolicyRules {
    pub(crate) fn from_policy(policy: &RoutingPolicyView, requested_model: &str) -> Self {
        let mut compiled = Self::default();
        let req_lower = requested_model.trim().to_ascii_lowercase();

        let mut ordered_rules: Vec<_> = policy.rules.iter().filter(|r| r.enabled).collect();
        ordered_rules.sort_by_key(|r| (r.priority, r.id));

        for rule in ordered_rules {
            if !rule_matches_condition(&rule.conditions, &req_lower) {
                continue;
            }

            match rule.rule_type.trim().to_ascii_lowercase().as_str() {
                "provider_priority" => {
                    if let Some(priority) = rule
                        .actions
                        .get("priority")
                        .and_then(Value::as_i64)
                        .and_then(|v| i32::try_from(v).ok())
                    {
                        if let Some(key) = extract_provider_key(&rule.actions) {
                            compiled.provider_priorities.insert(key, priority);
                        }
                    }
                }
                "provider_weight" => {
                    if let Some(weight) = rule
                        .actions
                        .get("weight")
                        .and_then(Value::as_u64)
                        .and_then(|v| u32::try_from(v).ok())
                    {
                        if weight > 0 {
                            if let Some(key) = extract_provider_key(&rule.actions) {
                                compiled.provider_weights.insert(key, weight);
                            }
                        }
                    }
                }
                "provider_restriction" => {
                    if let Some(arr) = rule
                        .actions
                        .get("allowed_providers")
                        .and_then(Value::as_array)
                    {
                        let set: HashSet<String> = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                            .collect();
                        if !set.is_empty() {
                            compiled.allowed_providers = Some(set);
                        }
                    }
                    if let Some(arr) = rule
                        .actions
                        .get("excluded_providers")
                        .and_then(Value::as_array)
                    {
                        for item in arr.iter().filter_map(Value::as_str) {
                            let norm = item.trim().to_ascii_lowercase();
                            if !norm.is_empty() {
                                compiled.excluded_providers.insert(norm);
                            }
                        }
                    }
                }
                "fallback_models" => {
                    if let Some(arr) = rule
                        .actions
                        .get("fallback_models")
                        .and_then(Value::as_array)
                    {
                        for item in arr.iter().filter_map(Value::as_str) {
                            let trimmed = item.trim().to_owned();
                            if !trimmed.is_empty()
                                && !compiled.authorized_fallback_models.contains(&trimmed)
                            {
                                compiled.authorized_fallback_models.push(trimmed);
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        compiled
    }
}

fn rule_matches_condition(conditions: &Value, requested_model_lower: &str) -> bool {
    let Some(obj) = conditions.as_object() else {
        return true;
    };
    if let Some(expected) = obj.get("requested_model").and_then(Value::as_str) {
        let exp = expected.trim().to_ascii_lowercase();
        if !exp.is_empty() && exp != "*" && exp != requested_model_lower {
            return false;
        }
    }
    true
}

fn extract_provider_key(actions: &Value) -> Option<String> {
    actions
        .get("provider_id")
        .or_else(|| actions.get("provider_slug"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}
