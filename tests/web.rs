use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use axum::Router;
use regex::Regex;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use vatopp::evidence::Eligibility;
use vatopp::web::{router, App};

const PASSWORD: &str = "test-admin-pass-7f3a91";
static ENV_LOCK: Mutex<()> = Mutex::new(());

struct Client {
    app: Arc<App>,
    router: Router,
    cookie: Option<String>,
}

struct Resp {
    status: StatusCode,
    location: String,
    body: Vec<u8>,
}

impl Resp {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn setup() -> Client {
    let _g = ENV_LOCK.lock().unwrap();
    let dir = std::env::temp_dir().join(format!(
        "vatopp-web-{}-{}",
        std::process::id(),
        vatopp::web::auth::random_token()
    ));
    std::env::set_var("VATOPP_DISABLE_LLM", "1");
    std::env::set_var("VATOPP_ADMIN_USER", "admin");
    std::env::set_var("VATOPP_ADMIN_PASSWORD", PASSWORD);
    std::env::set_var("VATOPP_STATE_DIR", &dir);
    let app = Arc::new(App::new());
    Client { router: router(app.clone()), app, cookie: None }
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| {
            let enc: String = v
                .bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
                    b' ' => "+".into(),
                    _ => format!("%{b:02X}"),
                })
                .collect();
            format!("{k}={enc}")
        })
        .collect::<Vec<_>>()
        .join("&")
}

impl Client {
    async fn send(&mut self, req: axum::http::request::Builder, body: Body) -> Resp {
        let req = match &self.cookie {
            Some(c) => req.header(header::COOKIE, c),
            None => req,
        };
        let resp = self.router.clone().oneshot(req.body(body).unwrap()).await.unwrap();
        if let Some(sc) = resp.headers().get(header::SET_COOKIE) {
            let v = sc.to_str().unwrap();
            self.cookie = Some(v.split(';').next().unwrap().to_string());
        }
        let status = resp.status();
        let location =
            resp.headers().get(header::LOCATION).map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
        let body = to_bytes(resp.into_body(), 64 * 1024 * 1024).await.unwrap().to_vec();
        Resp { status, location, body }
    }

    async fn get(&mut self, url: &str) -> Resp {
        self.send(Request::get(url), Body::empty()).await
    }

    async fn post(&mut self, url: &str, pairs: &[(&str, &str)]) -> Resp {
        let req = Request::post(url).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        self.send(req, Body::from(form(pairs))).await
    }

    async fn upload(&mut self, url: &str, name: &str, content: &[u8], fields: &[(&str, &str)]) -> Resp {
        let boundary = "----vatoppboundary7MA4YWxk";
        let mut body = Vec::new();
        for (k, v) in fields {
            body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").bytes());
        }
        body.extend(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: text/csv\r\n\r\n"
            )
            .bytes(),
        );
        body.extend_from_slice(content);
        body.extend(format!("\r\n--{boundary}--\r\n").bytes());
        let req = Request::post(url).header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"));
        self.send(req, Body::from(body)).await
    }

    async fn login(&mut self) -> String {
        let r = self.post("/login", &[("username", "admin"), ("password", PASSWORD)]).await;
        assert_eq!(r.status, StatusCode::SEE_OTHER);
        assert_eq!(r.location, "/data");
        csrf_of(&self.get("/data").await.text())
    }
}

fn csrf_of(html: &str) -> String {
    Regex::new(r#"name="csrf" value="([^"]+)""#).unwrap().captures(html).expect("csrf field")[1].to_string()
}

fn run_id_of(html: &str) -> String {
    Regex::new(r"RUN-\d{8}-\d{6}-[0-9A-F]{4}").unwrap().find(html).expect("run id").as_str().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn viewer_pages_render() {
    let mut c = setup();
    for url in [
        "/",
        "/explorer",
        "/explorer?signal=untapped&region=C",
        "/explorer?signal=seasonal",
        "/explorer?signal=blue_ocean&category=L",
        "/evidence",
        "/methodology",
        "/agent",
        "/reports",
        "/login",
        "/api/health",
        "/static/app.css",
        "/static/app.js",
    ] {
        let r = c.get(url).await;
        assert_eq!(r.status, StatusCode::OK, "{url}: {}", r.text().chars().take(600).collect::<String>());
    }
    let home = c.get("/").await.text();
    assert!(home.contains("SYNTHETIC DATA") && home.contains("Viewer · read only") && !home.contains("Data Management"));
    let store = c.app.data.active_store().unwrap();
    let scr = c.app.data.screening(&store);
    let ev_id = scr.get("emerging").candidates[0].clone();
    assert_eq!(c.get(&format!("/evidence/{ev_id}")).await.status, StatusCode::OK);
    assert!(c.get(&format!("/evidence/{ev_id}/drawer")).await.text().contains("Open full evidence page"));
    assert_eq!(c.get("/evidence/EV-EMG-ZZ-000000").await.status, StatusCode::NOT_FOUND);
    assert_eq!(c.get("/no-such-page").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn suppressed_cell_shows_no_values() {
    let mut c = setup();
    let store = c.app.data.active_store().unwrap();
    let scr = c.app.data.screening(&store);
    let sup = scr
        .get("emerging")
        .evidence
        .iter()
        .find(|e| e.eligibility == Eligibility::Suppressed)
        .expect("a suppressed segment")
        .evidence_id
        .clone();
    let page = c.get(&format!("/evidence/{sup}")).await.text();
    assert!(page.contains("is suppressed") && !page.contains("Numerator"));
}

#[tokio::test(flavor = "multi_thread")]
async fn viewer_cannot_reach_admin_actions() {
    let mut c = setup();
    assert_eq!(c.get("/data").await.status, StatusCode::FORBIDDEN);
    let r = c.upload("/data/import", "x.csv", b"a,b\n1,2\n", &[("mode", "new")]).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(c.post("/data/generate", &[("seed", "1")]).await.status, StatusCode::FORBIDDEN);
    assert_eq!(c.post("/data/xxxxxxxx/activate", &[]).await.status, StatusCode::FORBIDDEN);
    assert_eq!(c.get("/data/samples/template_invoices.csv").await.status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_answers_and_refuses() {
    let mut c = setup();
    let q = "Which categories in Region C show persistent growth and high external sourcing?";
    let r = c.post("/agent", &[("question", q), ("mode", "quick")]).await;
    let text = r.text();
    assert_eq!(r.status, StatusCode::OK, "{}", text.chars().take(800).collect::<String>());
    assert!(text.contains("EV-EMG-CP-") && text.contains("EV-UNT-CP-"));
    let run_id = run_id_of(&text);
    assert_eq!(c.get(&format!("/reports/{run_id}")).await.status, StatusCode::OK);
    let docx = c.get(&format!("/reports/{run_id}/export.docx")).await;
    assert_eq!(docx.status, StatusCode::OK);
    assert_eq!(&docx.body[..2], b"PK");
    assert!(c.get(&format!("/reports/{run_id}/export.html")).await.text().contains("Screening brief"));
    let refused = c.post("/agent", &[("question", "Which taxpayer sells the most to S-C-0003?"), ("mode", "quick")]).await.text();
    let after = refused.split("Request declined").nth(1).expect("declined notice");
    assert!(!after.chars().take(400).collect::<String>().contains("EV-"));
}

#[tokio::test(flavor = "multi_thread")]
async fn login_rejects_bad_password_and_locks_out() {
    let mut c = setup();
    for _ in 0..5 {
        let r = c.post("/login", &[("username", "admin"), ("password", "wrong")]).await;
        assert_eq!(r.location, "/login?error=invalid");
    }
    let r = c.post("/login", &[("username", "admin"), ("password", PASSWORD)]).await;
    assert_eq!(r.location, "/login?error=locked");
}

#[tokio::test(flavor = "multi_thread")]
async fn admin_import_activate_and_review() {
    let mut c = setup();
    let csrf = c.login().await;
    assert!(c.get("/").await.text().contains("Data Management"));
    let samples = vatopp::config::root().join("data").join("samples");
    let bad = std::fs::read(samples.join("sample_bad_schema.csv")).unwrap();
    let r = c.upload("/data/import", "bad.csv", &bad, &[("mode", "new"), ("csrf", &csrf)]).await;
    assert!(r.location.contains("err=") && r.location.contains("seller_region"), "{}", r.location);
    assert_eq!(c.post("/data/generate", &[("seed", "3")]).await.status, StatusCode::BAD_REQUEST);
    let good = std::fs::read(samples.join("sample_with_quality_issues.csv")).unwrap();
    let r = c.upload("/data/import", "q.csv", &good, &[("mode", "new"), ("csrf", &csrf)]).await;
    assert!(r.location.contains("msg="), "{}", r.location);
    let reg = c.app.data.load_registry();
    let staged: Vec<_> = reg.datasets.iter().filter(|d| !d.builtin).cloned().collect();
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].qa.as_ref().unwrap()["eligible_rows"], 370);
    let builtin = reg.active.clone().unwrap_or_else(|| c.app.data.active_version());
    c.post("/data/generate", &[("seed", "11"), ("csrf", &csrf)]).await;
    let gen = c
        .app
        .data
        .load_registry()
        .datasets
        .into_iter()
        .find(|d| d.source == "generator" && !d.builtin)
        .expect("generated dataset");
    c.post(&format!("/data/{}/activate", gen.version), &[("csrf", &csrf)]).await;
    assert_eq!(c.app.data.load_registry().active.as_deref(), Some(gen.version.as_str()));
    assert!(c.get("/").await.text().contains(&gen.version));
    let r = c.post(&format!("/data/{}/delete", gen.version), &[("csrf", &csrf)]).await;
    assert!(r.location.contains("err="), "{}", r.location);
    c.post(&format!("/data/{builtin}/activate"), &[("csrf", &csrf)]).await;
    c.post(&format!("/data/{}/delete", staged[0].version), &[("csrf", &csrf)]).await;
    assert!(c.app.data.load_registry().datasets.iter().all(|d| d.version != staged[0].version));
    let page = c.post("/agent", &[("question", "Which segments have a recurring seasonal peak?"), ("mode", "quick")]).await;
    let run_id = run_id_of(&page.text());
    let r = c.post(&format!("/reports/{run_id}/review"), &[("status", "Approved"), ("opinion", "ok")]).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    c.post(
        &format!("/reports/{run_id}/review"),
        &[("status", "Approved"), ("opinion", "Checked peaks."), ("csrf", &csrf)],
    )
    .await;
    assert_eq!(c.app.data.load_reviews()[&run_id].status, "Approved");
    let actions: Vec<String> =
        c.app.data.audit_tail(50).iter().filter_map(|a| a["action"].as_str().map(String::from)).collect();
    for a in ["auth.login", "dataset.staged", "dataset.activated", "dataset.deleted", "brief.review"] {
        assert!(actions.iter().any(|x| x == a), "{a} missing from {actions:?}");
    }
    let _ = std::fs::remove_dir_all(&c.app.data.state_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn logout_drops_admin() {
    let mut c = setup();
    let csrf = c.login().await;
    c.post("/logout", &[("csrf", &csrf)]).await;
    assert_eq!(c.get("/data").await.status, StatusCode::FORBIDDEN);
}
