// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use serde::Deserialize;
use serde_json::{Value, json};

use super::engine::{Engine, RequestDetails};
use super::rule::ResourceType;
use super::store::{DYNAMIC_RULESET_ID, SESSION_RULESET_ID};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UpdateRuleOptions {
    #[serde(default)]
    remove_rule_ids: Option<Vec<i64>>,
    #[serde(default)]
    add_rules: Option<Vec<Value>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GetRulesFilter {
    #[serde(default)]
    rule_ids: Option<Vec<i64>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UpdateRulesetOptions {
    #[serde(default)]
    disable_ruleset_ids: Option<Vec<String>>,
    #[serde(default)]
    enable_ruleset_ids: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateStaticRulesOptions {
    ruleset_id: String,
    #[serde(default)]
    disable_rule_ids: Option<Vec<u32>>,
    #[serde(default)]
    enable_rule_ids: Option<Vec<u32>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RulesetFilter {
    ruleset_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegexOptions {
    regex: String,
    #[serde(default)]
    is_case_sensitive: Option<bool>,
    #[serde(default)]
    #[allow(dead_code)]
    require_capturing: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestRequest {
    url: String,
    #[serde(default)]
    initiator: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    tab_id: Option<i64>,
    #[serde(default)]
    response_headers: Option<Value>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct MatchedRulesFilter {
    #[serde(default)]
    tab_id: Option<i64>,
    #[serde(default)]
    min_time_stamp: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TabActionCountUpdate {
    tab_id: i64,
    increment: i64,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ExtensionActionOptions {
    #[serde(default)]
    display_action_count_as_badge_text: Option<bool>,
    #[serde(default)]
    tab_update: Option<TabActionCountUpdate>,
}

fn args<T: for<'de> Deserialize<'de> + Default>(v: &Value) -> Result<T, String> {
    if v.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(v.clone()).map_err(|e| format!("Invalid arguments: {e}"))
}

fn args_req<T: for<'de> Deserialize<'de>>(v: &Value) -> Result<T, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("Invalid arguments: {e}"))
}

pub(crate) fn headers_from_json(v: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                match val {
                    Value::Array(items) => {
                        for i in items {
                            if let Some(s) = i.as_str() {
                                out.push((k.clone(), s.to_string()));
                            }
                        }
                    }
                    Value::String(s) => out.push((k.clone(), s.clone())),
                    _ => {}
                }
            }
        }
        Value::Array(items) => {
            for i in items {
                let name = i.get("name").and_then(|n| n.as_str());
                let value = i.get("value").and_then(|n| n.as_str());
                if let (Some(n), Some(v)) = (name, value) {
                    out.push((n.to_string(), v.to_string()));
                }
            }
        }
        _ => {}
    }
    out
}

impl Engine {
    pub fn constants(&self) -> Value {
        let l = &self.limits;
        json!({
            "GUARANTEED_MINIMUM_STATIC_RULES": l.guaranteed_static_rules,
            "MAX_NUMBER_OF_STATIC_RULESETS": l.max_static_rulesets,
            "MAX_NUMBER_OF_ENABLED_STATIC_RULESETS": l.max_enabled_static_rulesets,
            "MAX_NUMBER_OF_DYNAMIC_RULES": l.max_dynamic_rules,
            "MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES": l.max_unsafe_dynamic_rules,
            "MAX_NUMBER_OF_SESSION_RULES": l.max_session_rules,
            "MAX_NUMBER_OF_UNSAFE_SESSION_RULES": l.max_unsafe_session_rules,
            "MAX_NUMBER_OF_DYNAMIC_AND_SESSION_RULES": l.max_dynamic_rules,
            "MAX_NUMBER_OF_REGEX_RULES": l.max_regex_rules,
            "MAX_NUMBER_OF_DISABLED_STATIC_RULES": l.max_disabled_static_rules,
            "MAX_GETMATCHEDRULES_CALLS_PER_INTERVAL": 20,
            "GETMATCHEDRULES_QUOTA_INTERVAL": 10,
            "DYNAMIC_RULESET_ID": DYNAMIC_RULESET_ID,
            "SESSION_RULESET_ID": SESSION_RULESET_ID,
        })
    }

    pub fn call(&mut self, ext_id: &str, method: &str, a: &Value) -> Result<Value, String> {
        match method {
            "updateDynamicRules" | "updateSessionRules" => {
                let o: UpdateRuleOptions = args(a)?;
                let remove = o.remove_rule_ids.unwrap_or_default();
                let add = o.add_rules.unwrap_or_default();
                if method == "updateDynamicRules" {
                    self.update_dynamic_rules(ext_id, &remove, &add)?;
                } else {
                    self.update_session_rules(ext_id, &remove, &add)?;
                }
                Ok(Value::Null)
            }
            "getDynamicRules" | "getSessionRules" => {
                let f: GetRulesFilter = args(a)?;
                let rules = if method == "getDynamicRules" {
                    self.get_dynamic_rules(ext_id, f.rule_ids.as_deref())?
                } else {
                    self.get_session_rules(ext_id, f.rule_ids.as_deref())?
                };
                let filled: Vec<Value> = rules
                    .into_iter()
                    .map(|mut r| {
                        r.priority = Some(r.priority());
                        serde_json::to_value(r).unwrap_or(Value::Null)
                    })
                    .collect();
                Ok(Value::Array(filled))
            }
            "updateEnabledRulesets" => {
                let o: UpdateRulesetOptions = args(a)?;
                self.update_enabled_rulesets(
                    ext_id,
                    &o.disable_ruleset_ids.unwrap_or_default(),
                    &o.enable_ruleset_ids.unwrap_or_default(),
                )?;
                Ok(Value::Null)
            }
            "getEnabledRulesets" => Ok(json!(self.get_enabled_rulesets(ext_id)?)),
            "updateStaticRules" => {
                let o: UpdateStaticRulesOptions = args_req(a)?;
                self.update_static_rules(
                    ext_id,
                    &o.ruleset_id,
                    &o.disable_rule_ids.unwrap_or_default(),
                    &o.enable_rule_ids.unwrap_or_default(),
                )?;
                Ok(Value::Null)
            }
            "getDisabledRuleIds" => {
                let o: RulesetFilter = args_req(a)?;
                Ok(json!(self.get_disabled_rule_ids(ext_id, &o.ruleset_id)?))
            }
            "getAvailableStaticRuleCount" => {
                Ok(json!(self.get_available_static_rule_count(ext_id)?))
            }
            "isRegexSupported" => {
                let o: RegexOptions = args_req(a)?;
                Ok(
                    match self.is_regex_supported(&o.regex, o.is_case_sensitive.unwrap_or(false)) {
                        Ok(()) => json!({ "isSupported": true }),
                        Err(r) => json!({ "isSupported": false, "reason": r.as_str() }),
                    },
                )
            }
            "testMatchOutcome" => {
                let o: TestRequest = args_req(a)?;
                let rt = ResourceType::parse(&o.kind)
                    .ok_or_else(|| format!("Invalid resource type: {}.", o.kind))?;
                let mut d = RequestDetails::new(&o.url, rt);
                d.initiator = o.initiator;
                d.method = o.method.unwrap_or_else(|| "get".to_string());
                d.tab_id = o.tab_id.unwrap_or(-1);
                let headers = o.response_headers.as_ref().map(headers_from_json);
                let matched = self.test_match_outcome(ext_id, &d, headers.as_deref())?;
                let list: Vec<Value> = matched
                    .into_iter()
                    .map(|m| json!({ "ruleId": m.rule_id, "rulesetId": m.ruleset_id }))
                    .collect();
                Ok(json!({ "matchedRules": list }))
            }
            "getMatchedRules" => {
                let f: MatchedRulesFilter = args(a)?;
                let list: Vec<Value> = self
                    .matched_rules(ext_id, f.tab_id, f.min_time_stamp)?
                    .into_iter()
                    .map(|m| {
                        json!({
                            "rule": { "ruleId": m.rule_id, "rulesetId": m.ruleset_id },
                            "tabId": m.tab_id,
                            "timeStamp": m.time_stamp,
                        })
                    })
                    .collect();
                Ok(json!({ "rulesMatchedInfo": list }))
            }
            "setExtensionActionOptions" => {
                let o: ExtensionActionOptions = args(a)?;
                self.set_extension_action_options(
                    ext_id,
                    o.display_action_count_as_badge_text,
                    o.tab_update.map(|t| (t.tab_id, t.increment)),
                )?;
                Ok(Value::Null)
            }
            _ => Err(format!("Unknown declarativeNetRequest method: {method}.")),
        }
    }
}
