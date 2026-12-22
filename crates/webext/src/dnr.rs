// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

mod api;
mod compile;
mod engine;
mod frames;
mod headers;
mod index;
mod redirect;
mod regexrule;
mod rule;
mod store;
mod urlfilter;

#[cfg(test)]
mod realsets;
#[cfg(test)]
mod tests;

pub use compile::RuleScope;
pub use engine::{
    AncestorFrame, Engine, ExtensionStats, FrameAllow, HostAccessFn, MatchedRule, MatchedRuleInfo,
    Outcome, RequestDetails, Verdict,
};
pub use frames::FrameTracker;
pub use headers::{HeaderChange, apply_request_header_changes, apply_response_header_changes};
pub use index::IndexStats;
pub use regexrule::RegexUnsupported;
pub use rule::{
    ActionType, DomainType, HeaderInfo, HeaderOperation, ModifyHeaderInfo, QueryKeyValue,
    QueryTransform, Redirect, RequestMethod, ResourceType, Rule, RuleAction, RuleCondition,
    RuleResource, UrlTransform,
};
pub use store::{DYNAMIC_RULESET_ID, ExtensionConfig, Limits, LoadReport, SESSION_RULESET_ID};
