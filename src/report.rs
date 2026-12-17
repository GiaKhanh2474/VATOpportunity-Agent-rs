use crate::agent::narrator::{key_facts, signal_label};
use crate::agent::orchestrator::RunResult;
use crate::config::SYNTHETIC_BANNER;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Cursor, Write};

pub const LIMITATIONS: [&str; 6] = [
    "Synthetic data for demonstration only; no real taxpayer is represented.",
    "Invoice value is a proxy for demand and supply; it is not output, capacity or profit.",
    "Growth in invoice value can reflect price changes or circular invoicing; compare invoice counts and buyer \
     numbers before drawing conclusions.",
    "Seller presence counts sellers that issued invoices, not firms able to supply.",
    "Cells with too few buyers or sellers, or dominated by a few sellers, are suppressed and never shown as zero.",
    "Findings are screening hypotheses for human review, not policy, investment or enforcement decisions.",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    pub status: String,
    pub opinion: String,
    pub reviewer: String,
    pub updated_at: String,
}

pub fn outcome_title(outcome: &str) -> &'static str {
    match outcome {
        "NO_CANDIDATES" => "Screening brief: no qualifying segment",
        "REFUSED" => "Request declined",
        "CLARIFY" => "Clarification needed",
        "ERROR" => "Run failed",
        _ => "Screening brief",
    }
}

pub fn brief_context(run: &RunResult, review: Option<&Review>) -> Value {
    let status = review.map(|r| r.status.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Draft".into());
    let summary = if run.narrative.summary.is_empty() { run.message.clone() } else { run.narrative.summary.clone() };
    json!({
        "title": outcome_title(&run.outcome),
        "status": status,
        "opinion": review.map(|r| r.opinion.clone()).unwrap_or_default(),
        "reviewer": review.map(|r| r.reviewer.clone()).unwrap_or_default(),
        "reviewed_at": review.map(|r| r.updated_at.clone()).unwrap_or_default(),
        "limitations": LIMITATIONS,
        "banner": SYNTHETIC_BANNER,
        "summary": summary,
        "next_steps": run.narrative.next_steps,
        "narrative_findings": run.narrative.findings,
    })
}

pub fn findings_context(run: &RunResult) -> Value {
    Value::Array(
        run.findings
            .iter()
            .map(|f| {
                let facts: Vec<Value> =
                    f.evidence.iter().map(|e| json!({"ev": e, "facts": key_facts(e)})).collect();
                json!({"key": f.key, "label": f.label, "signals": f.signals, "evidence": f.evidence, "facts": facts})
            })
            .collect(),
    )
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn run_xml(text: &str, bold: bool, size_half_points: u32, color: Option<&str>) -> String {
    let mut props = String::new();
    if bold {
        props.push_str("<w:b/>");
    }
    if let Some(c) = color {
        props.push_str(&format!("<w:color w:val=\"{c}\"/>"));
    }
    props.push_str(&format!("<w:sz w:val=\"{size_half_points}\"/><w:szCs w:val=\"{size_half_points}\"/>"));
    let lines: Vec<String> =
        text.split('\n').map(|l| format!("<w:t xml:space=\"preserve\">{}</w:t>", xml(l))).collect();
    format!("<w:r><w:rPr>{props}</w:rPr>{}</w:r>", lines.join("<w:br/>"))
}

fn para(text: &str) -> String {
    format!("<w:p>{}</w:p>", run_xml(text, false, 24, None))
}

fn heading(text: &str, size_pt: u32, color: &str, center: bool) -> String {
    let align = if center { "<w:pPr><w:jc w:val=\"center\"/></w:pPr>" } else { "" };
    format!("<w:p>{align}{}</w:p>", run_xml(text, true, size_pt * 2, Some(color)))
}

fn list_item(text: &str, marker: &str) -> String {
    format!(
        "<w:p><w:pPr><w:ind w:left=\"567\" w:hanging=\"283\"/></w:pPr>{}</w:p>",
        run_xml(&format!("{marker}\t{text}"), false, 24, None)
    )
}

fn table(rows: &[Vec<String>], header: bool) -> String {
    let border = "<w:tblBorders><w:top w:val=\"single\" w:sz=\"4\"/><w:left w:val=\"single\" w:sz=\"4\"/>\
                  <w:bottom w:val=\"single\" w:sz=\"4\"/><w:right w:val=\"single\" w:sz=\"4\"/>\
                  <w:insideH w:val=\"single\" w:sz=\"4\"/><w:insideV w:val=\"single\" w:sz=\"4\"/></w:tblBorders>";
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let cells: String = row
                .iter()
                .map(|c| format!("<w:tc><w:p>{}</w:p></w:tc>", run_xml(c, header && i == 0, 22, None)))
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    format!("<w:tbl><w:tblPr><w:tblW w:w=\"5000\" w:type=\"pct\"/>{border}</w:tblPr>{body}</w:tbl><w:p/>")
}

pub fn brief_docx(run: &RunResult, review: Option<&Review>) -> anyhow::Result<Vec<u8>> {
    let b = brief_context(run, review);
    let s = |k: &str| b.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let blue = "015293";
    let mut body = String::new();
    body.push_str(&heading(SYNTHETIC_BANNER, 9, "B45F06", true));
    body.push_str(&heading("VATOpportunity Agent", 20, blue, true));
    body.push_str(&heading(&s("title"), 14, "333333", true));
    let planner = if run.plan_source.is_empty() { "policy guard".to_string() } else { run.plan_source.clone() };
    let meta: Vec<Vec<String>> = [
        ("Run ID", run.run_id.clone()),
        ("Created", run.created_at.clone()),
        ("Question", run.question.clone()),
        ("Dataset version", run.dataset_version.clone()),
        ("Metric version", run.metric_version.clone()),
        ("Planner", planner),
        ("Model", run.model.clone()),
        ("Review status", s("status")),
    ]
    .into_iter()
    .map(|(k, v)| vec![k.to_string(), v])
    .collect();
    body.push_str(&table(&meta, false));
    body.push_str(&heading("1. Conclusion", 13, blue, false));
    body.push_str(&para(&s("summary")));
    if !run.findings.is_empty() {
        body.push_str(&heading("2. Findings (values computed by code from evidence)", 13, blue, false));
        let mut rows = vec![vec![
            "Segment".to_string(),
            "Signals and verified values".to_string(),
            "Evidence IDs".to_string(),
        ]];
        for f in &run.findings {
            let values: Vec<String> =
                f.evidence.iter().map(|e| format!("{}: {}", signal_label(&e.tool), key_facts(e).join("; "))).collect();
            let ids: Vec<String> = f.evidence.iter().map(|e| e.evidence_id.clone()).collect();
            rows.push(vec![f.label.clone(), values.join("\n"), ids.join("\n")]);
        }
        body.push_str(&table(&rows, true));
    }
    if !run.narrative.next_steps.is_empty() {
        body.push_str(&heading("3. Suggested corroboration", 13, blue, false));
        for step in &run.narrative.next_steps {
            body.push_str(&list_item(step, "•"));
        }
    }
    body.push_str(&heading("4. Limitations", 13, blue, false));
    for l in LIMITATIONS {
        body.push_str(&list_item(l, "•"));
    }
    body.push_str(&heading("5. Provenance", 13, blue, false));
    for (i, t) in run.trace.iter().enumerate() {
        body.push_str(&list_item(&format!("{} [{}] {}", t.state, t.status, t.detail), &format!("{}.", i + 1)));
    }
    if let Some(v) = &run.verification {
        let narrative = if v.narrative_issues.is_empty() {
            String::new()
        } else {
            format!(
                " The local model's explanation failed the claim check ({} issue(s)) and was replaced by \
                 code-generated text.",
                v.narrative_issues.len()
            )
        };
        body.push_str(&para(&format!(
            "Verification: {} metrics recomputed, {} independent checks, {} issue(s).{narrative}",
            v.checked_metrics,
            v.independent_checks,
            v.issues.len()
        )));
    }
    body.push_str(&heading("6. Reviewer opinion", 13, blue, false));
    let opinion = s("opinion");
    body.push_str(&para(if opinion.is_empty() { "(no opinion recorded)" } else { &opinion }));
    if !s("reviewer").is_empty() {
        body.push_str(&para(&format!("Status: {} · {} · {}", s("status"), s("reviewer"), s("reviewed_at"))));
    }
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{body}\
         <w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"2098\" w:right=\"1474\" w:bottom=\"1984\" \
         w:left=\"1587\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );
    let styles = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults><w:rPrDefault>\
        <w:rPr><w:rFonts w:ascii=\"Times New Roman\" w:hAnsi=\"Times New Roman\" w:cs=\"Times New Roman\" \
        w:eastAsia=\"SimSun\"/><w:sz w:val=\"24\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr>\
        <w:spacing w:after=\"120\"/></w:pPr></w:pPrDefault></w:docDefaults></w:styles>";
    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
        <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
        <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
        <Override PartName=\"/word/document.xml\" \
        ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
        <Override PartName=\"/word/styles.xml\" \
        ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>";
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" \
        Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" \
        Target=\"word/document.xml\"/></Relationships>";
    let doc_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" \
        Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" \
        Target=\"styles.xml\"/></Relationships>";
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in [
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/styles.xml", styles),
        ("word/document.xml", document.as_str()),
    ] {
        zip.start_file(name, opts)?;
        zip.write_all(data.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
