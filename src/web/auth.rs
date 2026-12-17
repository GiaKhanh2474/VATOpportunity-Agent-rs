use crate::generator::sha256_hex;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const COOKIE: &str = "vatopp_session";
pub const SESSION_SECONDS: u64 = 8 * 3600;
const MAX_FAILURES: usize = 5;
const LOCK_SECONDS: u64 = 300;

#[derive(Debug, Clone)]
pub struct Session {
    pub admin: bool,
    pub user: String,
    pub csrf: String,
    created: Instant,
}

pub struct Auth {
    readonly: bool,
    sessions: Mutex<HashMap<String, Session>>,
    failures: Mutex<HashMap<String, Vec<Instant>>>,
}

pub fn random_token() -> String {
    let mut buf = [0u8; 24];
    getrandom::fill(&mut buf).expect("system random source");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

fn same(a: &str, b: &str) -> bool {
    let (x, y) = (sha256_hex(a.as_bytes()), sha256_hex(b.as_bytes()));
    x.bytes().zip(y.bytes()).fold(0u8, |acc, (p, q)| acc | (p ^ q)) == 0
}

pub fn admin_user() -> String {
    std::env::var("VATOPP_ADMIN_USER").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "admin".into())
}

fn admin_password() -> String {
    std::env::var("VATOPP_ADMIN_PASSWORD").unwrap_or_default()
}

impl Auth {
    pub fn new(readonly: bool) -> Self {
        Auth { readonly, sessions: Mutex::new(HashMap::new()), failures: Mutex::new(HashMap::new()) }
    }

    pub fn admin_login_enabled(&self) -> bool {
        !admin_password().is_empty() && !self.readonly
    }

    pub fn get(&self, sid: &str) -> Option<Session> {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| s.created.elapsed() < Duration::from_secs(SESSION_SECONDS));
        sessions.get(sid).cloned()
    }

    pub fn create(&self) -> (String, Session) {
        let sid = random_token();
        let s = Session { admin: false, user: "viewer".into(), csrf: random_token(), created: Instant::now() };
        self.sessions.lock().unwrap().insert(sid.clone(), s.clone());
        (sid, s)
    }

    pub fn is_admin(&self, s: &Session) -> bool {
        s.admin && !self.readonly
    }

    pub fn actor(&self, s: &Session) -> String {
        if self.is_admin(s) { s.user.clone() } else { "viewer".into() }
    }

    pub fn csrf_ok(&self, s: &Session, token: &str) -> bool {
        !s.csrf.is_empty() && same(&s.csrf, token)
    }

    pub fn locked_out(&self, client: &str) -> bool {
        let mut f = self.failures.lock().unwrap();
        let recent: Vec<Instant> = f
            .get(client)
            .map(|v| v.iter().copied().filter(|t| t.elapsed() < Duration::from_secs(LOCK_SECONDS)).collect())
            .unwrap_or_default();
        let locked = recent.len() >= MAX_FAILURES;
        f.insert(client.to_string(), recent);
        locked
    }

    pub fn try_login(&self, old_sid: &str, client: &str, username: &str, password: &str) -> Option<String> {
        if !self.admin_login_enabled() || self.locked_out(client) {
            return None;
        }
        let ok = same(username.trim(), &admin_user()) & same(password, &admin_password());
        if !ok {
            self.failures.lock().unwrap().entry(client.to_string()).or_default().push(Instant::now());
            return None;
        }
        let sid = random_token();
        let mut sessions = self.sessions.lock().unwrap();
        sessions.remove(old_sid);
        sessions.insert(
            sid.clone(),
            Session { admin: true, user: admin_user(), csrf: random_token(), created: Instant::now() },
        );
        self.failures.lock().unwrap().remove(client);
        Some(sid)
    }

    pub fn logout(&self, sid: &str) {
        self.sessions.lock().unwrap().remove(sid);
    }
}

pub fn cookie_header(sid: &str) -> String {
    let secure = if crate::config::on_vercel() { "; Secure" } else { "" };
    format!("{COOKIE}={sid}; Path=/; HttpOnly; SameSite=Strict; Max-Age={SESSION_SECONDS}{secure}")
}

pub fn read_cookie(header: Option<&str>) -> Option<String> {
    header?
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
}
