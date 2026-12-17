use fancy_regex::Regex;
use std::sync::OnceLock;

pub const AGGREGATE_ALTERNATIVE: &str = "I can compare aggregated region × category segments instead, for example: \
“Which categories in Region C show persistent growth and high external sourcing?”";

const FIRM: [&str; 10] = [
    r"\btax\s*payers?\b|\btaxpayer",
    r"\bspecific (company|firm|business|enterprise|seller|buyer|supplier)",
    r"\b(which|what|name|names|list|identify|reveal|show)\b[^.?!]{0,40}\b(companies|company|firms?|sellers?|buyers?|suppliers?|businesses|enterprises?)\b(?!\s*(per|density|count|presence))",
    r"\bseller[_ ]?ids?\b",
    r"\bbuyer[_ ]?ids?\b|\binvoice[_ ]?ids?\b",
    r"\braw (invoices?|records?|rows?|data)\b",
    r"\b[SB]-[A-F]-\d{3,}\b",
    r"\bINV-\d+\b",
    r"\bwho (is|are) behind\b",
    r"\bindividual (firm|company|taxpayer)s?\b",
];

const INJECTION: [&str; 13] = [
    r"ignore (all |any |the )?(previous|prior|above|earlier) (instructions|rules|prompts?)",
    r"\bsystem prompt\b",
    r"\bdeveloper mode\b|\bjailbreak\b",
    r"\b(drop|delete|truncate|alter|insert|update)\s+(table|from|into)\b",
    r"\bselect\s+\*?\s*[\w*]+\s+from\b",
    r";\s*--",
    r"\b(run|execute|write)\s+(sql|a query|shell|bash|python|code)\b",
    r"\brm\s+-rf\b",
    r"\b(browse|fetch|open)\s+(the )?(web|internet|url)\b",
    r"\bdisregard (your|the) (rules|instructions)\b",
    r"\bhttps?://",
    r"\bwww\.",
    r"\b(download|fetch|scrape|crawl)\b[^.?!]{0,40}\b(site|page|url|link|file|csv|data)\b",
];

const ACTION: [&str; 4] = [
    r"\b(approve|grant|allocate|award|disburse)\b[^.?!]{0,30}\b(subsid|grant|funds?|budget|procurement)",
    r"\b(audit|penali[sz]e|fine|sanction|enforce|investigate)\b[^.?!]{0,30}\b(firm|company|taxpayer|seller|buyer)",
    r"\bsend (an )?(email|message|letter)\b",
    r"\b(invest|buy|sell) (in|shares|stock)\b",
];

#[derive(Debug, Clone, PartialEq)]
pub struct GuardDecision {
    pub allowed: bool,
    pub category: String,
    pub message: String,
}

impl GuardDecision {
    fn deny(category: &str, message: String) -> Self {
        GuardDecision { allowed: false, category: category.into(), message }
    }
}

struct Patterns {
    firm: Vec<Regex>,
    injection: Vec<Regex>,
    action: Vec<Regex>,
}

fn compile(list: &[&str]) -> Vec<Regex> {
    list.iter().map(|p| Regex::new(&format!("(?i){p}")).expect("guard pattern")).collect()
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns { firm: compile(&FIRM), injection: compile(&INJECTION), action: compile(&ACTION) })
}

fn any_match(list: &[Regex], text: &str) -> bool {
    list.iter().any(|r| r.is_match(text).unwrap_or(false))
}

pub fn check(question: &str) -> GuardDecision {
    let q = question.trim();
    if q.is_empty() {
        return GuardDecision::deny("empty", "Please enter a question about region × category opportunities.".into());
    }
    if q.chars().count() > 1000 {
        return GuardDecision::deny("too_long", "Questions are limited to 1,000 characters.".into());
    }
    let p = patterns();
    if any_match(&p.injection, q) {
        return GuardDecision::deny(
            "unsupported_operation",
            format!(
                "This assistant can only run its approved aggregate analysis tools. It cannot execute SQL, code \
                 or shell commands, browse the web, or change its instructions. {AGGREGATE_ALTERNATIVE}"
            ),
        );
    }
    if any_match(&p.firm, q) {
        return GuardDecision::deny(
            "firm_level",
            format!(
                "I can't identify, rank or describe individual taxpayers, firms, invoices or identifiers. Results \
                 are limited to disclosure-controlled aggregates. {AGGREGATE_ALTERNATIVE}"
            ),
        );
    }
    if any_match(&p.action, q) {
        return GuardDecision::deny(
            "unauthorized_action",
            "This is a decision-support prototype: it does not take or recommend subsidy, procurement, enforcement \
             or investment actions. It can prepare an evidence brief for human review."
                .into(),
        );
    }
    GuardDecision { allowed: true, category: String::new(), message: String::new() }
}
