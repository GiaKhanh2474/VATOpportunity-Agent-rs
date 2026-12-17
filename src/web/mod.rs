pub mod auth;
pub mod state;
pub mod templates;
pub mod views;

use crate::agent::guard;
use crate::agent::narrator::key_facts;
use crate::agent::orchestrator::{share, Orchestrator, SharedLlm};
use crate::config::{category_label, config, region_label, taxonomy};
use crate::llm::llm_disabled;
use crate::llm::ollama::{LlmConfig, OllamaClient};
use crate::report::{brief_context, brief_docx, findings_context};
use auth::{cookie_header, read_cookie, Auth, Session};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Multipart, Path, Query, Request, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use state::{qa_value, AppData, StateError, MAX_UPLOAD_MB, SIGNALS};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const EXAMPLES: [&str; 4] = [
    "Which categories in Region C show persistent growth and high external sourcing?",
    "Rank blue-ocean candidates for Logistics Services and check weight sensitivity",
    "Which segments have a recurring seasonal peak?",
    "How complete is the active dataset?",
];

const NAV: [(&str, &str, &str); 6] = [
    ("overview", "/", "Overview"),
    ("explorer", "/explorer", "Explorer"),
    ("agent", "/agent", "Agent"),
    ("reports", "/reports", "Reports"),
    ("evidence", "/evidence", "Evidence"),
    ("methodology", "/methodology", "Methodology"),
];

pub struct App {
    pub data: AppData,
    pub auth: Auth,
    pub llm_cfg: LlmConfig,
    status_client: Option<OllamaClient>,
    pub llm: Option<SharedLlm>,
    llm_status: Mutex<Option<(Instant, Value)>>,
}

type Shared = Arc<App>;

impl App {
    pub fn new() -> Self {
        let data = AppData::new();
        let llm_cfg = LlmConfig::load();
        let (status_client, llm) = if llm_disabled() {
            (None, None)
        } else {
            (Some(OllamaClient::new(llm_cfg.clone())), Some(share(Box::new(OllamaClient::new(llm_cfg.clone())))))
        };
        App { auth: Auth::new(data.readonly), data, llm_cfg, status_client, llm, llm_status: Mutex::new(None) }
    }

    pub fn llm_status(&self) -> Value {
        let Some(client) = &self.status_client else {
            return json!({"ready": false, "label": "Local LLM off in this deployment: deterministic planner",
                          "model": "", "device": "", "detail": {}});
        };
        if let Some((at, v)) = self.llm_status.lock().unwrap().as_ref() {
            if at.elapsed() < Duration::from_secs(20) {
                return v.clone();
            }
        }
        let st = client.status();
        let ready = st.server_up && st.model_installed;
        let device = match &st.loaded {
            Some(l) if l.gpu_share_pct > 0 => format!("GPU {}%", l.gpu_share_pct),
            Some(_) => "CPU".to_string(),
            None => st.recommendation.device.to_uppercase(),
        };
        let label = if ready {
            format!("Local LLM {} · {device}", st.model)
        } else {
            "Local LLM not running: deterministic planner (start Ollama to enable)".to_string()
        };
        let v = json!({"ready": ready, "label": label, "model": st.model, "device": device, "detail": st});
        *self.llm_status.lock().unwrap() = Some((Instant::now(), v.clone()));
        v
    }

    fn llm_ready(&self) -> bool {
        self.llm_status()["ready"].as_bool().unwrap_or(false)
    }

    pub fn prepare(&self) {
        if let Ok(store) = self.data.active_store() {
            self.data.screening(&store);
        }
        if let Some(c) = &self.status_client {
            if c.available() {
                let _ = c.warmup();
            }
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
struct Sid(String);

async fn session_layer(State(app): State<Shared>, mut req: Request, next: Next) -> Response {
    let existing = read_cookie(req.headers().get(COOKIE).and_then(|h| h.to_str().ok()));
    let (sid, created) = match existing.filter(|s| app.auth.get(s).is_some()) {
        Some(s) => (s, false),
        None => (app.auth.create().0, true),
    };
    req.extensions_mut().insert(Sid(sid.clone()));
    let mut resp = next.run(req).await;
    if created && !resp.headers().contains_key(SET_COOKIE) {
        if let Ok(v) = HeaderValue::from_str(&cookie_header(&sid)) {
            resp.headers_mut().insert(SET_COOKIE, v);
        }
    }
    resp
}

pub struct Ctx {
    app: Shared,
    sid: String,
    sess: Session,
    client: String,
    api: bool,
}

impl FromRequestParts<Shared> for Ctx {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &Shared) -> Result<Self, Self::Rejection> {
        let sid = parts.extensions.get::<Sid>().map(|s| s.0.clone()).unwrap_or_default();
        let sess = app.auth.get(&sid).unwrap_or_else(|| app.auth.create().1);
        let forwarded = crate::config::on_vercel()
            .then(|| parts.headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()))
            .flatten()
            .and_then(|v| v.split(',').next())
            .map(|ip| ip.trim().to_string())
            .filter(|ip| !ip.is_empty());
        let client = forwarded
            .or_else(|| parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string()))
            .unwrap_or_else(|| "unknown".into());
        Ok(Ctx { app: app.clone(), sid, sess, client, api: parts.uri.path().starts_with("/api/") })
    }
}

fn render(name: &str, ctx: &Value, status: StatusCode) -> Response {
    match templates::render(name, ctx) {
        Ok(html) => (status, Html(html)).into_response(),
        Err(e) => {
            let mut msg = format!("Template error in {name}: {e}");
            let mut src = std::error::Error::source(&e);
            while let Some(s) = src {
                msg.push_str(&format!("\n{s}"));
                src = s.source();
            }
            (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response()
        }
    }
}

fn q(text: &str) -> String {
    text.chars()
        .take(300)
        .collect::<String>()
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

impl Ctx {
    fn is_admin(&self) -> bool {
        self.app.auth.is_admin(&self.sess)
    }

    fn actor(&self) -> String {
        self.app.auth.actor(&self.sess)
    }

    fn base(&self, active: &str) -> Result<Map<String, Value>, Response> {
        let app = &self.app;
        let store = app.data.active_store().map_err(|e| self.plain_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
        let entry = app.data.dataset_entry(&store.dataset_version).map(|e| json!(e)).unwrap_or(json!({}));
        let mut nav: Vec<Value> = NAV.iter().map(|(k, h, l)| json!([k, h, l])).collect();
        if self.is_admin() {
            nav.push(json!(["data", "/data", "Data"]));
        }
        let w = store.windows;
        let mut m = Map::new();
        m.insert("active".into(), json!(active));
        m.insert("nav".into(), json!(nav));
        m.insert("role".into(), json!(if self.is_admin() { "admin" } else { "viewer" }));
        m.insert("admin_enabled".into(), json!(app.auth.admin_login_enabled()));
        m.insert("readonly".into(), json!(app.data.readonly));
        m.insert("csrf".into(), json!(self.sess.csrf));
        m.insert("store".into(), json!({"dataset_version": store.dataset_version}));
        m.insert("dataset".into(), entry);
        m.insert("qa".into(), qa_value(&store.qa));
        m.insert("windows".into(), json!({"current": w.current_str(), "reference": w.reference_str()}));
        m.insert("metric_version".into(), json!(config().metric_version));
        m.insert("llm".into(), app.llm_status());
        m.insert("now".into(), json!(state::now()));
        m.insert("hot".into(), views::hot_list(&app.data.screening(&store), 10));
        m.insert("recent".into(), json!(app.data.list_runs(5)));
        Ok(m)
    }

    fn page(&self, name: &str, active: &str, extra: Value) -> Response {
        self.page_status(name, active, extra, StatusCode::OK)
    }

    fn page_status(&self, name: &str, active: &str, extra: Value, status: StatusCode) -> Response {
        let mut ctx = match self.base(active) {
            Ok(c) => c,
            Err(r) => return r,
        };
        if let Value::Object(e) = extra {
            ctx.extend(e);
        }
        render(name, &Value::Object(ctx), status)
    }

    fn plain_error(&self, status: StatusCode, detail: &str) -> Response {
        (status, detail.to_string()).into_response()
    }

    fn error(&self, status: StatusCode, detail: &str) -> Response {
        if self.api {
            return (status, Json(json!({"detail": detail}))).into_response();
        }
        self.page_status("error.html", "", json!({"status": status.as_u16(), "detail": detail}), status)
    }

    fn require_admin(&self, token: Option<&str>) -> Result<(), Response> {
        if !self.is_admin() {
            return Err(self.error(StatusCode::FORBIDDEN, "Administrator sign-in required."));
        }
        if let Some(t) = token {
            if !self.app.auth.csrf_ok(&self.sess, t) {
                return Err(self.error(StatusCode::BAD_REQUEST, "Form expired. Reload the page and try again."));
            }
        }
        Ok(())
    }

    fn state_error(&self, e: StateError) -> Response {
        match e {
            StateError::NotFound(m) => self.error(StatusCode::NOT_FOUND, &m),
            StateError::Permission(m) => self.error(StatusCode::FORBIDDEN, &m),
            StateError::Schema(m) => self.error(StatusCode::BAD_REQUEST, &m),
            StateError::Other(e) => self.error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        }
    }
}

async fn blocking<F: FnOnce() -> Response + Send + 'static>(f: F) -> Response {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("worker failed: {e}")).into_response())
}

async fn overview(ctx: Ctx) -> Response {
    blocking(move || {
        let store = match ctx.app.data.active_store() {
            Ok(s) => s,
            Err(e) => return ctx.state_error(e),
        };
        let scr = ctx.app.data.screening(&store);
        ctx.page("overview.html", "overview", json!({"ov": views::overview(&store, &scr)}))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ExplorerQ {
    signal: String,
    region: String,
    category: String,
}

async fn explorer(ctx: Ctx, Query(p): Query<ExplorerQ>) -> Response {
    blocking(move || {
        let signal = if SIGNALS.iter().any(|(k, _, _)| *k == p.signal) { p.signal.clone() } else { "emerging".into() };
        let tax = taxonomy();
        let region = if tax.regions.contains_key(&p.region) { p.region.clone() } else { String::new() };
        let category = if tax.categories.contains_key(&p.category) { p.category.clone() } else { String::new() };
        let store = match ctx.app.data.active_store() {
            Ok(s) => s,
            Err(e) => return ctx.state_error(e),
        };
        let scr = ctx.app.data.screening(&store);
        let rows = views::explorer_rows(&scr, &signal, &region, &category);
        let n_candidates = rows.iter().filter(|r| r["status"] == "candidate").count();
        let signals: Map<String, Value> =
            SIGNALS.iter().map(|(k, tool, label)| (k.to_string(), json!([tool, label, null]))).collect();
        let columns: Vec<&str> = views::columns(&signal).iter().map(|(c, _)| *c).collect();
        ctx.page(
            "explorer.html",
            "explorer",
            json!({"signal": signal, "region": region, "category": category, "rows": rows, "columns": columns,
                   "signals": signals, "tax": tax, "column_help": views::column_help(),
                   "n_candidates": n_candidates}),
        )
    })
    .await
}

fn evidence_ctx(ctx: &Ctx, evidence_id: &str) -> Result<Value, Response> {
    let store = ctx.app.data.active_store().map_err(|e| ctx.state_error(e))?;
    let scr = ctx.app.data.screening(&store);
    let Some(ev) = scr.evidence_by_id(evidence_id) else {
        return Err(ctx.error(StatusCode::NOT_FOUND, "Unknown evidence id for the active dataset."));
    };
    Ok(json!({
        "ev": ev, "facts": key_facts(ev), "status": views::status_of(ev),
        "series": views::segment_series(&store, ev), "peers": views::peer_benchmark(&scr, ev),
        "suppressed": ev.eligibility == crate::evidence::Eligibility::Suppressed,
    }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SearchQ {
    q: String,
}

async fn evidence_library(ctx: Ctx, Query(p): Query<SearchQ>) -> Response {
    blocking(move || {
        let store = match ctx.app.data.active_store() {
            Ok(s) => s,
            Err(e) => return ctx.state_error(e),
        };
        let scr = ctx.app.data.screening(&store);
        let mut items = Vec::new();
        for (key, _, label) in SIGNALS {
            for ev in scr.get(key).candidate_evidence() {
                let facts: Vec<String> = key_facts(ev).into_iter().take(2).collect();
                items.push(json!({"id": ev.evidence_id, "signal": label,
                    "segment": format!("{} · {}", region_label(&ev.region), category_label(&ev.category)),
                    "facts": facts}));
            }
        }
        let cov = scr.coverage();
        let facts: Vec<String> = key_facts(cov).into_iter().take(2).collect();
        items.push(json!({"id": cov.evidence_id, "signal": "Coverage", "segment": "All segments", "facts": facts}));
        if !p.q.is_empty() {
            let needle = p.q.to_lowercase();
            items.retain(|i| {
                format!("{}{}{}", i["id"].as_str().unwrap_or(""), i["segment"].as_str().unwrap_or(""), i["signal"].as_str().unwrap_or(""))
                    .to_lowercase()
                    .contains(&needle)
            });
        }
        ctx.page("evidence_library.html", "evidence", json!({"items": items, "q": p.q}))
    })
    .await
}

async fn evidence_detail(ctx: Ctx, Path(id): Path<String>) -> Response {
    blocking(move || match evidence_ctx(&ctx, &id) {
        Ok(v) => ctx.page("evidence.html", "evidence", v),
        Err(r) => r,
    })
    .await
}

async fn evidence_drawer(ctx: Ctx, Path(id): Path<String>) -> Response {
    blocking(move || match evidence_ctx(&ctx, &id) {
        Ok(v) => render("_drawer.html", &v, StatusCode::OK),
        Err(r) => r,
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RunQ {
    run: String,
}

fn agent_view(ctx: &Ctx, run: Option<Arc<crate::agent::orchestrator::RunResult>>, question: &str, mode: &str) -> Response {
    let findings = run.as_deref().map(findings_context).unwrap_or(json!([]));
    ctx.page(
        "agent.html",
        "agent",
        json!({"examples": EXAMPLES, "run": run.as_deref(), "question": question, "mode": mode, "findings": findings}),
    )
}

async fn agent_page(ctx: Ctx, Query(p): Query<RunQ>) -> Response {
    blocking(move || {
        let run = if p.run.is_empty() { None } else { ctx.app.data.get_run(&p.run) };
        let question = run.as_ref().map(|r| r.question.clone()).unwrap_or_default();
        let mode = if ctx.app.llm_ready() { "thorough" } else { "quick" };
        agent_view(&ctx, run, &question, mode)
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AskForm {
    question: String,
    mode: String,
}

async fn agent_run(ctx: Ctx, Form(f): Form<AskForm>) -> Response {
    blocking(move || {
        let question: String = f.question.trim().chars().take(1000).collect();
        let mode = if f.mode.is_empty() { "quick".to_string() } else { f.mode.clone() };
        let store = match ctx.app.data.active_store() {
            Ok(s) => s,
            Err(e) => return ctx.state_error(e),
        };
        let llm = if mode == "thorough" && ctx.app.llm_ready() { ctx.app.llm.clone() } else { None };
        let orch = Orchestrator::new(store, llm, Some(ctx.app.data.runs_dir.clone()));
        let run = ctx.app.data.save_run(orch.run(&question));
        agent_view(&ctx, Some(run), &question, &mode)
    })
    .await
}

async fn reports(ctx: Ctx) -> Response {
    blocking(move || ctx.page("reports.html", "reports", json!({"runs": ctx.app.data.list_runs(50)}))).await
}

async fn report_detail(ctx: Ctx, Path(run_id): Path<String>) -> Response {
    blocking(move || {
        let Some(run) = ctx.app.data.get_run(&run_id) else {
            return ctx.error(StatusCode::NOT_FOUND, "Unknown run id. Runs on the public demo are kept briefly.");
        };
        let reviews = ctx.app.data.load_reviews();
        let b = brief_context(&run, reviews.get(&run_id));
        ctx.page("report.html", "reports", json!({"run": &*run, "b": b, "findings": findings_context(&run)}))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ReviewForm {
    status: String,
    opinion: String,
    csrf: String,
}

async fn report_review(ctx: Ctx, Path(run_id): Path<String>, Form(f): Form<ReviewForm>) -> Response {
    blocking(move || {
        if let Err(r) = ctx.require_admin(Some(&f.csrf)) {
            return r;
        }
        if ctx.app.data.get_run(&run_id).is_none() {
            return ctx.error(StatusCode::NOT_FOUND, "Unknown run id.");
        }
        match ctx.app.data.set_review(&run_id, &f.status, &f.opinion, &ctx.actor()) {
            Ok(_) => Redirect::to(&format!("/reports/{run_id}")).into_response(),
            Err(e) => ctx.state_error(e),
        }
    })
    .await
}

async fn report_export_html(ctx: Ctx, Path(run_id): Path<String>) -> Response {
    blocking(move || {
        let Some(run) = ctx.app.data.get_run(&run_id) else {
            return ctx.error(StatusCode::NOT_FOUND, "Unknown run id.");
        };
        let reviews = ctx.app.data.load_reviews();
        let v = json!({"run": &*run, "b": brief_context(&run, reviews.get(&run_id)), "findings": findings_context(&run)});
        let mut resp = render("report_export.html", &v, StatusCode::OK);
        if let Ok(h) = HeaderValue::from_str(&format!("attachment; filename=\"{run_id}.html\"")) {
            resp.headers_mut().insert(CONTENT_DISPOSITION, h);
        }
        resp
    })
    .await
}

async fn report_export_docx(ctx: Ctx, Path(run_id): Path<String>) -> Response {
    blocking(move || {
        let Some(run) = ctx.app.data.get_run(&run_id) else {
            return ctx.error(StatusCode::NOT_FOUND, "Unknown run id.");
        };
        let reviews = ctx.app.data.load_reviews();
        match brief_docx(&run, reviews.get(&run_id)) {
            Ok(bytes) => (
                [
                    (CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.wordprocessingml.document".to_string()),
                    (CONTENT_DISPOSITION, format!("attachment; filename=\"{run_id}.docx\"")),
                ],
                bytes,
            )
                .into_response(),
            Err(e) => ctx.error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        }
    })
    .await
}

async fn methodology(ctx: Ctx) -> Response {
    blocking(move || ctx.page("methodology.html", "methodology", json!({"cfg": config(), "tax": taxonomy()}))).await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ErrorQ {
    error: String,
}

async fn login_page(ctx: Ctx, Query(p): Query<ErrorQ>) -> Response {
    blocking(move || ctx.page("login.html", "", json!({"error": p.error}))).await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LoginForm {
    username: String,
    password: String,
}

async fn login(ctx: Ctx, Form(f): Form<LoginForm>) -> Response {
    let auth = &ctx.app.auth;
    if auth.locked_out(&ctx.client) {
        return Redirect::to("/login?error=locked").into_response();
    }
    match auth.try_login(&ctx.sid, &ctx.client, &f.username, &f.password) {
        Some(sid) => {
            ctx.app.data.audit(&auth::admin_user(), "auth.login", json!({}));
            ([(SET_COOKIE, cookie_header(&sid))], Redirect::to("/data")).into_response()
        }
        None => Redirect::to("/login?error=invalid").into_response(),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CsrfForm {
    csrf: String,
}

async fn logout(ctx: Ctx, Form(f): Form<CsrfForm>) -> Response {
    if ctx.is_admin() && ctx.app.auth.csrf_ok(&ctx.sess, &f.csrf) {
        ctx.app.data.audit(&ctx.actor(), "auth.logout", json!({}));
    }
    ctx.app.auth.logout(&ctx.sid);
    Redirect::to("/").into_response()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MsgQ {
    msg: String,
    err: String,
}

async fn data_page(ctx: Ctx, Query(p): Query<MsgQ>) -> Response {
    blocking(move || {
        if let Err(r) = ctx.require_admin(None) {
            return r;
        }
        let d = &ctx.app.data;
        let detail = ctx.app.llm_status().get("detail").cloned().unwrap_or(json!({}));
        ctx.page(
            "data.html",
            "data",
            json!({"reg": d.load_registry(), "samples": d.samples(), "audit": d.audit_tail(30), "msg": p.msg,
                   "err": p.err, "max_mb": MAX_UPLOAD_MB, "llm_detail": detail, "llm_cfg": ctx.app.llm_cfg,
                   "required": crate::generator::COLUMNS}),
        )
    })
    .await
}

async fn data_import(ctx: Ctx, mut mp: Multipart) -> Response {
    let (mut csrf, mut mode, mut filename, mut content) = (String::new(), "new".to_string(), String::new(), Vec::new());
    loop {
        match mp.next_field().await {
            Ok(Some(field)) => {
                let name = field.name().unwrap_or("").to_string();
                if name == "file" {
                    filename = field.file_name().unwrap_or("upload.csv").to_string();
                    match field.bytes().await {
                        Ok(b) => content = b.to_vec(),
                        Err(e) => return Redirect::to(&format!("/data?err={}", q(&format!("Upload failed: {e}")))).into_response(),
                    }
                } else {
                    let text = field.text().await.unwrap_or_default();
                    match name.as_str() {
                        "csrf" => csrf = text,
                        "mode" => mode = text,
                        _ => {}
                    }
                }
            }
            Ok(None) => break,
            Err(e) => return Redirect::to(&format!("/data?err={}", q(&format!("Upload failed: {e}")))).into_response(),
        }
    }
    blocking(move || {
        if let Err(r) = ctx.require_admin(Some(&csrf)) {
            return r;
        }
        match ctx.app.data.import_csv(&content, &filename, &mode, &ctx.actor()) {
            Ok(entry) => {
                let qa = entry.qa.clone().unwrap_or(json!({}));
                let n = |k: &str| crate::agent::narrator::thousands(qa[k].as_f64().unwrap_or(0.0));
                let msg = format!(
                    "Validated {} rows ({} eligible) as {}. Review the QA report, then activate.",
                    n("total_rows"),
                    n("eligible_rows"),
                    entry.version
                );
                Redirect::to(&format!("/data?msg={}", q(&msg))).into_response()
            }
            Err(StateError::NotFound(m)) | Err(StateError::Permission(m)) | Err(StateError::Schema(m)) => {
                Redirect::to(&format!("/data?err={}", q(&m))).into_response()
            }
            Err(StateError::Other(e)) => Redirect::to(&format!("/data?err={}", q(&e.to_string()))).into_response(),
        }
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SeedForm {
    seed: String,
    csrf: String,
}

async fn data_generate(ctx: Ctx, Form(f): Form<SeedForm>) -> Response {
    blocking(move || {
        if let Err(r) = ctx.require_admin(Some(&f.csrf)) {
            return r;
        }
        let Some(seed) = f.seed.trim().parse::<u64>().ok().filter(|s| *s <= 1_000_000) else {
            return Redirect::to(&format!("/data?err={}", q("Seed must be between 0 and 1,000,000."))).into_response();
        };
        match ctx.app.data.generate_dataset(seed, &ctx.actor()) {
            Ok(entry) => Redirect::to(&format!(
                "/data?msg={}",
                q(&format!("Generated {}. Activate it to analyse it.", entry.version))
            ))
            .into_response(),
            Err(e) => Redirect::to(&format!("/data?err={}", q(&e.to_string()))).into_response(),
        }
    })
    .await
}

async fn data_activate(ctx: Ctx, Path(version): Path<String>, Form(f): Form<CsrfForm>) -> Response {
    blocking(move || {
        if let Err(r) = ctx.require_admin(Some(&f.csrf)) {
            return r;
        }
        match ctx.app.data.activate(&version, &ctx.actor()) {
            Ok(()) => {
                let _ = ctx.app.data.active_store().map(|s| ctx.app.data.screening(&s));
                Redirect::to(&format!(
                    "/data?msg={}",
                    q(&format!("{version} is now the active dataset for all users and the agent."))
                ))
                .into_response()
            }
            Err(e) => ctx.state_error(e),
        }
    })
    .await
}

async fn data_delete(ctx: Ctx, Path(version): Path<String>, Form(f): Form<CsrfForm>) -> Response {
    blocking(move || {
        if let Err(r) = ctx.require_admin(Some(&f.csrf)) {
            return r;
        }
        match ctx.app.data.delete_dataset(&version, &ctx.actor()) {
            Ok(()) => Redirect::to(&format!("/data?msg={}", q(&format!("{version} deleted.")))).into_response(),
            Err(e) => Redirect::to(&format!("/data?err={}", q(&e.to_string()))).into_response(),
        }
    })
    .await
}

async fn data_sample(ctx: Ctx, Path(name): Path<String>) -> Response {
    blocking(move || {
        if let Err(r) = ctx.require_admin(None) {
            return r;
        }
        let ok_name = name.ends_with(".csv") && !name.contains(['/', '\\']) && !name.contains("..");
        let path = ctx.app.data.samples_dir.join(&name);
        match std::fs::read(&path).ok().filter(|_| ok_name) {
            Some(bytes) => (
                [(CONTENT_TYPE, "text/csv".to_string()), (CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))],
                bytes,
            )
                .into_response(),
            None => ctx.error(StatusCode::NOT_FOUND, "Unknown sample file."),
        }
    })
    .await
}

async fn api_health(ctx: Ctx) -> Response {
    blocking(move || match ctx.app.data.active_store() {
        Ok(store) => Json(json!({"ok": true, "dataset_version": store.dataset_version, "readonly": ctx.app.data.readonly,
                                 "llm": ctx.app.llm_status()["label"]}))
        .into_response(),
        Err(e) => ctx.state_error(e),
    })
    .await
}

async fn api_guard(Query(p): Query<SearchQ>) -> Response {
    let d = guard::check(&p.q);
    Json(json!({"allowed": d.allowed, "category": d.category})).into_response()
}

async fn static_file(Path(name): Path<String>) -> Response {
    let ctype = match name.as_str() {
        "app.css" => "text/css; charset=utf-8",
        "app.js" => "application/javascript; charset=utf-8",
        _ => return (StatusCode::NOT_FOUND, "Not found").into_response(),
    };
    match std::fs::read(crate::config::root().join("web").join("static").join(&name)) {
        Ok(bytes) => ([(CONTENT_TYPE, ctype)], bytes).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "Not found").into_response(),
    }
}

async fn not_found(ctx: Ctx) -> Response {
    blocking(move || ctx.error(StatusCode::NOT_FOUND, "Not found.")).await
}

pub fn router(app: Shared) -> Router {
    Router::new()
        .route("/", get(overview))
        .route("/explorer", get(explorer))
        .route("/evidence", get(evidence_library))
        .route("/evidence/{id}", get(evidence_detail))
        .route("/evidence/{id}/drawer", get(evidence_drawer))
        .route("/agent", get(agent_page).post(agent_run))
        .route("/reports", get(reports))
        .route("/reports/{run_id}", get(report_detail))
        .route("/reports/{run_id}/review", post(report_review))
        .route("/reports/{run_id}/export.html", get(report_export_html))
        .route("/reports/{run_id}/export.docx", get(report_export_docx))
        .route("/methodology", get(methodology))
        .route("/login", get(login_page).post(login))
        .route("/logout", post(logout))
        .route("/data", get(data_page))
        .route("/data/import", post(data_import))
        .route("/data/generate", post(data_generate))
        .route("/data/{version}/activate", post(data_activate))
        .route("/data/{version}/delete", post(data_delete))
        .route("/data/samples/{name}", get(data_sample))
        .route("/api/health", get(api_health))
        .route("/api/guard", get(api_guard))
        .route("/static/{name}", get(static_file))
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(MAX_UPLOAD_MB * 1024 * 1024 + 64 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), session_layer))
        .with_state(app)
}

pub fn serve(host: &str, port: u16) -> anyhow::Result<()> {
    let app = Arc::new(App::new());
    let warm = app.clone();
    std::thread::spawn(move || warm.prepare());
    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        println!("VATOpportunity Agent listening on http://{addr}");
        axum::serve(listener, router(app).into_make_service_with_connect_info::<SocketAddr>()).await?;
        Ok(())
    })
}
