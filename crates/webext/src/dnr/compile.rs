// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use url::Url;

use super::regexrule::{
    RegexFilter, RegexUnsupported, build_regex, check_substitution, parse_regex,
};
use super::rule::{
    ActionType, DomainType, HeaderInfo, HeaderOperation, ModifyHeaderInfo, Redirect, ResourceType,
    Rule,
};
use super::urlfilter::UrlPattern;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleScope {
    Static,
    Dynamic,
    Session,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CompileOptions {
    pub scope: RuleScope,
    pub regex_size_limit: usize,
    pub build_regex_now: bool,
}

pub(crate) const METHOD_NONE_BIT: u16 = 1 << 15;
pub(crate) const ALL_METHODS: u16 = 0x01ff | METHOD_NONE_BIT;
pub(crate) const ALL_TYPES: u16 = 0x7fff;

const APPENDABLE_REQUEST_HEADERS: &[&str] = &[
    "accept",
    "accept-encoding",
    "accept-language",
    "access-control-request-headers",
    "cache-control",
    "connection",
    "content-language",
    "cookie",
    "forwarded",
    "if-match",
    "if-none-match",
    "keep-alive",
    "range",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "user-agent",
    "via",
    "want-digest",
    "x-forwarded-for",
];

pub(crate) fn is_appendable_request_header(name: &str) -> bool {
    APPENDABLE_REQUEST_HEADERS.contains(&name)
}

#[derive(Debug)]
pub(crate) enum Filter {
    Any,
    Url(UrlPattern),
    Regex(Box<RegexFilter>),
}

#[derive(Debug)]
pub(crate) struct DomainList {
    buf: Box<str>,
    ends: Box<[u32]>,
}

impl DomainList {
    pub fn new(mut items: Vec<String>) -> DomainList {
        items.sort();
        items.dedup();
        let mut buf = String::with_capacity(items.iter().map(|s| s.len()).sum());
        let mut ends = Vec::with_capacity(items.len());
        for s in &items {
            buf.push_str(s);
            ends.push(buf.len() as u32);
        }
        DomainList {
            buf: buf.into_boxed_str(),
            ends: ends.into_boxed_slice(),
        }
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn get(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.buf[start..self.ends[i] as usize]
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        (0..self.len()).map(|i| self.get(i))
    }

    pub fn contains(&self, s: &str) -> bool {
        let (mut lo, mut hi) = (0usize, self.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.get(mid).cmp(s) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return true,
            }
        }
        false
    }

    pub fn has_suffix_of(&self, host: &str, ip: bool) -> bool {
        if self.contains(host) {
            return true;
        }
        if ip {
            return false;
        }
        let mut rest = host;
        while let Some(i) = rest.find('.') {
            rest = &rest[i + 1..];
            if !rest.is_empty() && self.contains(rest) {
                return true;
            }
        }
        false
    }
}

#[derive(Debug)]
pub(crate) struct DomainCond {
    pub include: Option<DomainList>,
    pub exclude: Option<DomainList>,
}

#[derive(Debug)]
pub(crate) struct TabCond {
    pub include: Option<Box<[i64]>>,
    pub exclude: Option<Box<[i64]>>,
}

#[derive(Debug)]
pub(crate) struct HeaderCond {
    pub name: Box<str>,
    pub values: Option<Box<[Box<[u8]>]>>,
    pub excluded: Option<Box<[Box<[u8]>]>>,
}

#[derive(Debug)]
pub(crate) struct ResponseCond {
    pub include: Option<Box<[HeaderCond]>>,
    pub exclude: Option<Box<[HeaderCond]>>,
}

#[derive(Debug, Clone)]
pub(crate) struct HeaderMod {
    pub name: Box<str>,
    pub op: HeaderOperation,
    pub value: Option<Box<str>>,
}

#[derive(Debug)]
pub(crate) struct HeaderMods {
    pub request: Box<[HeaderMod]>,
    pub response: Box<[HeaderMod]>,
}

#[derive(Debug)]
pub(crate) enum CAction {
    Block,
    Allow,
    AllowAll,
    Upgrade,
    Redirect(Box<Redirect>),
    ModifyHeaders(Box<HeaderMods>),
}

impl CAction {
    pub fn kind(&self) -> ActionType {
        match self {
            CAction::Block => ActionType::Block,
            CAction::Allow => ActionType::Allow,
            CAction::AllowAll => ActionType::AllowAllRequests,
            CAction::Upgrade => ActionType::UpgradeScheme,
            CAction::Redirect(_) => ActionType::Redirect,
            CAction::ModifyHeaders(_) => ActionType::ModifyHeaders,
        }
    }

    pub fn needs_host_access(&self) -> bool {
        matches!(self, CAction::Redirect(_) | CAction::ModifyHeaders(_))
    }
}

#[derive(Debug)]
pub(crate) struct CompiledRule {
    pub id: u32,
    pub priority: u32,
    pub action: CAction,
    pub filter: Filter,
    pub types: u16,
    pub methods: u16,
    pub domain_type: Option<DomainType>,
    pub initiator: Option<Box<DomainCond>>,
    pub request: Option<Box<DomainCond>>,
    pub tabs: Option<Box<TabCond>>,
    pub response: Option<Box<ResponseCond>>,
}

impl CompiledRule {
    pub fn is_regex(&self) -> bool {
        matches!(self.filter, Filter::Regex(_))
    }
}

fn e(id: i64, msg: &str) -> String {
    format!("Rule with id {id} {msg}")
}

pub(crate) fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

pub(crate) fn is_valid_header_value(value: &str) -> bool {
    !value.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n')
}

fn domain_list(
    id: i64,
    key: &str,
    list: &Option<Vec<String>>,
    allow_empty: bool,
) -> Result<Option<DomainList>, String> {
    let Some(list) = list else { return Ok(None) };
    if list.is_empty() {
        if allow_empty {
            return Ok(None);
        }
        return Err(e(
            id,
            &format!("cannot have an empty list as the value for \"{key}\" key."),
        ));
    }
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for d in list {
        if !d.is_ascii() {
            return Err(e(
                id,
                &format!("cannot have non-ascii characters as part of \"{key}\" key."),
            ));
        }
        if d.is_empty() {
            return Err(e(
                id,
                &format!("cannot have an empty value for \"{key}\" key."),
            ));
        }
        out.push(d.to_ascii_lowercase());
    }
    Ok(Some(DomainList::new(out)))
}

fn header_conds(
    id: i64,
    key: &str,
    list: &Option<Vec<HeaderInfo>>,
    allow_empty: bool,
) -> Result<Option<Box<[HeaderCond]>>, String> {
    let Some(list) = list else { return Ok(None) };
    if list.is_empty() {
        if allow_empty {
            return Ok(None);
        }
        return Err(e(
            id,
            &format!("cannot have an empty list as the value for \"{key}\" key."),
        ));
    }
    let mut out = Vec::with_capacity(list.len());
    for h in list {
        if !is_valid_header_name(&h.header) {
            return Err(e(id, "must specify a valid header name to be matched."));
        }
        let name = h.header.to_ascii_lowercase();
        let conv = |v: &Option<Vec<String>>,
                    sub: &str|
         -> Result<Option<Box<[Box<[u8]>]>>, String> {
            match v {
                None => Ok(None),
                Some(v) if v.is_empty() => Err(e(
                    id,
                    &format!("cannot have an empty list as the value for \"{key}.{sub}\" key."),
                )),
                Some(v) => {
                    let mut o = Vec::with_capacity(v.len());
                    for s in v {
                        if !is_valid_header_value(s) {
                            return Err(e(id, "must specify a valid header value to be matched."));
                        }
                        o.push(s.to_ascii_lowercase().into_bytes().into_boxed_slice());
                    }
                    Ok(Some(o.into_boxed_slice()))
                }
            }
        };
        out.push(HeaderCond {
            name: name.into_boxed_str(),
            values: conv(&h.values, "values")?,
            excluded: conv(&h.excluded_values, "excludedValues")?,
        });
    }
    Ok(Some(out.into_boxed_slice()))
}

fn header_mods(
    id: i64,
    list: &Option<Vec<ModifyHeaderInfo>>,
    key: &str,
    request: bool,
) -> Result<Box<[HeaderMod]>, String> {
    let Some(list) = list else {
        return Ok(Box::new([]));
    };
    if list.is_empty() {
        return Err(e(
            id,
            &format!("cannot have an empty list as the value for \"{key}\" key."),
        ));
    }
    let mut out = Vec::with_capacity(list.len());
    for h in list {
        if !is_valid_header_name(&h.header) {
            return Err(e(id, "must specify a valid header name to be modified."));
        }
        let name = h.header.to_ascii_lowercase();
        match h.operation {
            HeaderOperation::Remove => {
                if h.value.is_some() {
                    return Err(e(
                        id,
                        "must not provide a header value for a header to be removed.",
                    ));
                }
            }
            HeaderOperation::Append | HeaderOperation::Set => {
                let Some(v) = &h.value else {
                    return Err(e(
                        id,
                        "must provide a value for a header to be appended/set.",
                    ));
                };
                if !is_valid_header_value(v) {
                    return Err(e(
                        id,
                        "must provide a valid header value to be appended/set.",
                    ));
                }
                if request
                    && h.operation == HeaderOperation::Append
                    && !is_appendable_request_header(&name)
                {
                    return Err(e(
                        id,
                        &format!("must not specify the request header \"{name}\" to be appended."),
                    ));
                }
            }
        }
        out.push(HeaderMod {
            name: name.into_boxed_str(),
            op: h.operation,
            value: h.value.as_ref().map(|v| v.clone().into_boxed_str()),
        });
    }
    Ok(out.into_boxed_slice())
}

fn is_valid_host(host: &str) -> bool {
    !host.is_empty()
        && Url::parse(&format!("http://{host}/"))
            .map(|u| u.host_str().is_some())
            .unwrap_or(false)
}

fn validate_redirect(
    id: i64,
    r: &Redirect,
    has_regex: bool,
    captures: usize,
) -> Result<(), String> {
    if let Some(u) = &r.url {
        let parsed = Url::parse(u).map_err(|_| {
            e(
                id,
                "does not provide a valid URL for \"action.redirect.url\" key.",
            )
        })?;
        if parsed.scheme().eq_ignore_ascii_case("javascript") {
            return Err(e(
                id,
                "specifies an invalid javascript URL for \"action.redirect.url\" key.",
            ));
        }
        return Ok(());
    }
    if let Some(p) = &r.extension_path {
        if !p.starts_with('/') {
            return Err(e(
                id,
                "does not provide a valid extension path for \"action.redirect.extensionPath\" key. Extension paths should start with '/'.",
            ));
        }
        return Ok(());
    }
    if let Some(t) = &r.transform {
        if let Some(s) = &t.scheme {
            let s = s.to_ascii_lowercase();
            if !matches!(
                s.as_str(),
                "http" | "https" | "ftp" | "chrome-extension" | "moz-extension"
            ) {
                return Err(e(
                    id,
                    "specifies an invalid value for \"action.redirect.transform.scheme\" key. Allowed schemes are: \"http\", \"https\", \"ftp\", \"chrome-extension\".",
                ));
            }
        }
        if let Some(h) = &t.host {
            if !is_valid_host(h) {
                return Err(e(
                    id,
                    "specifies an invalid value for \"action.redirect.transform.host\" key.",
                ));
            }
        }
        if let Some(p) = &t.port {
            if !p.is_empty() && p.parse::<u16>().is_err() {
                return Err(e(
                    id,
                    "specifies an invalid value for \"action.redirect.transform.port\" key.",
                ));
            }
        }
        if let Some(q) = &t.query {
            if !q.is_empty() && !q.starts_with('?') {
                return Err(e(
                    id,
                    "specifies an invalid value for \"action.redirect.transform.query\" key. The query should be empty or begin with a '?'.",
                ));
            }
        }
        if let Some(f) = &t.fragment {
            if !f.is_empty() && !f.starts_with('#') {
                return Err(e(
                    id,
                    "specifies an invalid value for \"action.redirect.transform.fragment\" key. The fragment should be empty or begin with a '#'.",
                ));
            }
        }
        if t.query.is_some() && t.query_transform.is_some() {
            return Err(e(
                id,
                "cannot specify both \"action.redirect.transform.query\" and \"action.redirect.transform.queryTransform\" keys.",
            ));
        }
        if let Some(qt) = &t.query_transform {
            if qt.remove_params.as_ref().is_some_and(|v| v.is_empty()) {
                return Err(e(
                    id,
                    "cannot have an empty list as the value for \"action.redirect.transform.queryTransform.removeParams\" key.",
                ));
            }
            if qt
                .add_or_replace_params
                .as_ref()
                .is_some_and(|v| v.is_empty())
            {
                return Err(e(
                    id,
                    "cannot have an empty list as the value for \"action.redirect.transform.queryTransform.addOrReplaceParams\" key.",
                ));
            }
        }
        return Ok(());
    }
    if let Some(sub) = &r.regex_substitution {
        if !has_regex {
            return Err(e(
                id,
                "can't specify the \"action.redirect.regexSubstitution\" key without specifying the \"condition.regexFilter\" key.",
            ));
        }
        if !check_substitution(sub, captures) {
            return Err(e(
                id,
                "specified an incorrect value for the \"action.redirect.regexSubstitution\" key.",
            ));
        }
        return Ok(());
    }
    Err(e(
        id,
        "does not specify the value for \"action.redirect\" key. This is required for \"redirect\" rules.",
    ))
}

pub(crate) fn compile_rule(rule: &Rule, opts: &CompileOptions) -> Result<CompiledRule, String> {
    let id = rule.id;
    if id < 1 || id > u32::MAX as i64 {
        return Err(e(
            id,
            "has an invalid value for id key. This should be greater than or equal to 1.",
        ));
    }
    let priority = rule.priority();
    if priority < 1 || priority > i32::MAX as i64 {
        return Err(e(
            id,
            "has an invalid value for priority key. This should be greater than or equal to 1.",
        ));
    }
    let c = &rule.condition;
    let case_sensitive = c.is_url_filter_case_sensitive.unwrap_or(false);

    if c.url_filter.is_some() && c.regex_filter.is_some() {
        return Err(e(
            id,
            "can only specify one of \"urlFilter\" or \"regexFilter\" keys.",
        ));
    }
    let mut captures = 0;
    let filter = if let Some(f) = &c.url_filter {
        if f.is_empty() {
            return Err(e(id, "cannot have an empty value for \"urlFilter\" key."));
        }
        if !f.is_ascii() {
            return Err(e(
                id,
                "cannot have non-ascii characters as part of \"urlFilter\" key.",
            ));
        }
        match UrlPattern::parse(f, case_sensitive) {
            Ok(p) => {
                if p.start == super::urlfilter::Anchor::None
                    && !p.end
                    && p.body.iter().all(|&b| b == b'*')
                {
                    Filter::Any
                } else {
                    Filter::Url(p)
                }
            }
            Err(()) => return Err(e(id, "has an invalid value for \"urlFilter\" key.")),
        }
    } else if let Some(r) = &c.regex_filter {
        if r.is_empty() {
            return Err(e(id, "cannot have an empty value for \"regexFilter\" key."));
        }
        if !r.is_ascii() {
            return Err(e(
                id,
                "cannot have non-ascii characters as part of \"regexFilter\" key.",
            ));
        }
        let parsed = parse_regex(r).map_err(|_| {
            e(
                id,
                "specified an incorrect value for the \"regexFilter\" key.",
            )
        })?;
        if opts.build_regex_now {
            match build_regex(r, case_sensitive, opts.regex_size_limit) {
                Ok(_) => {}
                Err(RegexUnsupported::MemoryLimitExceeded) => {
                    return Err(e(
                        id,
                        "specified a more complex regex than allowed as part of the \"regexFilter\" key.",
                    ));
                }
                Err(RegexUnsupported::SyntaxError) => {
                    return Err(e(
                        id,
                        "specified an incorrect value for the \"regexFilter\" key.",
                    ));
                }
            }
        }
        captures = parsed.captures;
        Filter::Regex(Box::new(RegexFilter::new(
            r,
            case_sensitive,
            parsed.literal,
            opts.regex_size_limit,
        )))
    } else {
        Filter::Any
    };

    let inc_init = domain_list(id, "initiatorDomains", &c.initiator_domains, false)?;
    let exc_init = domain_list(
        id,
        "excludedInitiatorDomains",
        &c.excluded_initiator_domains,
        true,
    )?;
    let inc_legacy = domain_list(id, "domains", &c.domains, false)?;
    let exc_legacy = domain_list(id, "excludedDomains", &c.excluded_domains, true)?;
    let inc_req = domain_list(id, "requestDomains", &c.request_domains, false)?;
    let exc_req = domain_list(
        id,
        "excludedRequestDomains",
        &c.excluded_request_domains,
        true,
    )?;
    let init_inc = inc_init.or(inc_legacy);
    let init_exc = exc_init.or(exc_legacy);
    let initiator = if init_inc.is_some() || init_exc.is_some() {
        Some(Box::new(DomainCond {
            include: init_inc,
            exclude: init_exc,
        }))
    } else {
        None
    };
    let request = if inc_req.is_some() || exc_req.is_some() {
        Some(Box::new(DomainCond {
            include: inc_req,
            exclude: exc_req,
        }))
    } else {
        None
    };

    let kind = rule.action.kind;
    if let Some(rt) = &c.resource_types {
        if rt.is_empty() {
            return Err(e(
                id,
                "cannot have an empty list as the value for \"resourceTypes\" key.",
            ));
        }
    }
    let excl_types: u16 = c
        .excluded_resource_types
        .iter()
        .flatten()
        .fold(0, |m, t| m | t.bit());
    let types = match &c.resource_types {
        Some(rt) => {
            let inc = rt.iter().fold(0u16, |m, t| m | t.bit());
            if inc & excl_types != 0 {
                return Err(e(id, "includes and excludes the same resource."));
            }
            inc
        }
        None => {
            if kind == ActionType::AllowAllRequests {
                return Err(e(
                    id,
                    "is an \"allowAllRequests\" rule and must specify the \"resourceTypes\" key. It only supports the following resource types: \"main_frame\", \"sub_frame\".",
                ));
            }
            if c.excluded_resource_types.is_some() {
                ALL_TYPES & !excl_types
            } else {
                ALL_TYPES & !ResourceType::MainFrame.bit()
            }
        }
    };
    if types == 0 {
        return Err(e(id, "is not applicable to any resource type."));
    }
    if kind == ActionType::AllowAllRequests
        && types & !(ResourceType::MainFrame.bit() | ResourceType::SubFrame.bit()) != 0
    {
        return Err(e(
            id,
            "is an \"allowAllRequests\" rule and must specify the \"resourceTypes\" key. It only supports the following resource types: \"main_frame\", \"sub_frame\".",
        ));
    }

    if let Some(m) = &c.request_methods {
        if m.is_empty() {
            return Err(e(
                id,
                "cannot have an empty list as the value for \"requestMethods\" key.",
            ));
        }
    }
    let excl_methods: u16 = c
        .excluded_request_methods
        .iter()
        .flatten()
        .fold(0, |m, t| m | t.bit());
    let methods = match &c.request_methods {
        Some(m) => {
            let inc = m.iter().fold(0u16, |acc, t| acc | t.bit());
            if inc & excl_methods != 0 {
                return Err(e(id, "includes and excludes the same request method."));
            }
            inc
        }
        None => ALL_METHODS & !excl_methods,
    };

    let tabs = if c.tab_ids.is_some() || c.excluded_tab_ids.is_some() {
        if opts.scope != RuleScope::Session {
            return Err(e(
                id,
                "specifies a value for \"tabIds\" or \"excludedTabIds\" key. These are only supported for session-scoped rules.",
            ));
        }
        if c.tab_ids.as_ref().is_some_and(|t| t.is_empty()) {
            return Err(e(
                id,
                "cannot have an empty list as the value for \"tabIds\" key.",
            ));
        }
        let inc: Option<Vec<i64>> = c.tab_ids.clone();
        let exc: Option<Vec<i64>> = c.excluded_tab_ids.clone().filter(|v| !v.is_empty());
        if let (Some(i), Some(x)) = (&inc, &exc) {
            if i.iter().any(|t| x.contains(t)) {
                return Err(e(id, "includes and excludes the same tab ID."));
            }
        }
        Some(Box::new(TabCond {
            include: inc.map(|v| v.into_boxed_slice()),
            exclude: exc.map(|v| v.into_boxed_slice()),
        }))
    } else {
        None
    };

    let resp_inc = header_conds(id, "responseHeaders", &c.response_headers, false)?;
    let resp_exc = header_conds(
        id,
        "excludedResponseHeaders",
        &c.excluded_response_headers,
        true,
    )?;
    let response = if resp_inc.is_some() || resp_exc.is_some() {
        Some(Box::new(ResponseCond {
            include: resp_inc,
            exclude: resp_exc,
        }))
    } else {
        None
    };

    let action = match kind {
        ActionType::Block => CAction::Block,
        ActionType::Allow => CAction::Allow,
        ActionType::AllowAllRequests => CAction::AllowAll,
        ActionType::UpgradeScheme => CAction::Upgrade,
        ActionType::Redirect => {
            let Some(r) = &rule.action.redirect else {
                return Err(e(
                    id,
                    "does not specify the value for \"action.redirect\" key. This is required for \"redirect\" rules.",
                ));
            };
            validate_redirect(id, r, matches!(filter, Filter::Regex(_)), captures)?;
            CAction::Redirect(Box::new(r.clone()))
        }
        ActionType::ModifyHeaders => {
            let a = &rule.action;
            if a.request_headers.is_none() && a.response_headers.is_none() {
                return Err(e(
                    id,
                    "does not specify the value for \"action.requestHeaders\" or \"action.responseHeaders\" key. This is required for \"modifyHeaders\" rules.",
                ));
            }
            let request = header_mods(id, &a.request_headers, "action.requestHeaders", true)?;
            let response = header_mods(id, &a.response_headers, "action.responseHeaders", false)?;
            CAction::ModifyHeaders(Box::new(HeaderMods { request, response }))
        }
    };

    Ok(CompiledRule {
        id: id as u32,
        priority: priority as u32,
        action,
        filter,
        types,
        methods,
        domain_type: c.domain_type,
        initiator,
        request,
        tabs,
        response,
    })
}

pub(crate) fn header_value_matches(pattern: &[u8], value: &[u8]) -> bool {
    #[derive(Clone, Copy)]
    enum T {
        Star,
        Opt,
        Lit(u8),
    }
    let mut toks = Vec::with_capacity(pattern.len());
    let mut i = 0;
    while i < pattern.len() {
        match pattern[i] {
            b'\\' if i + 1 < pattern.len() => {
                toks.push(T::Lit(pattern[i + 1]));
                i += 2;
                continue;
            }
            b'*' => toks.push(T::Star),
            b'?' => toks.push(T::Opt),
            b => toks.push(T::Lit(b)),
        }
        i += 1;
    }
    let n = value.len();
    let mut cur = vec![false; n + 1];
    cur[0] = true;
    for t in &toks {
        let mut next = vec![false; n + 1];
        match t {
            T::Star => {
                let mut seen = false;
                for j in 0..=n {
                    seen |= cur[j];
                    next[j] = seen;
                }
            }
            T::Opt => {
                for j in 0..=n {
                    if cur[j] {
                        next[j] = true;
                        if j < n {
                            next[j + 1] = true;
                        }
                    }
                }
            }
            T::Lit(c) => {
                for j in 0..n {
                    if cur[j] && value[j].to_ascii_lowercase() == *c {
                        next[j + 1] = true;
                    }
                }
            }
        }
        cur = next;
    }
    cur[n]
}
