use crate::store::{atomic_write_json, load_json_typed};
use rand::RngCore;
use scrypt::{Params, scrypt};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

pub const SESSION_COOKIE: &str = "obl_session";
pub const SESSION_TTL_SECS: u64 = 12 * 3600;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);
const RATE_LIMIT_MAX_ATTEMPTS: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountFile {
    pub salt: String,
    pub hash: String,
}

#[derive(Debug, Clone)]
struct SessionEntry {
    expires_at: u64,
    salt: String,
}

pub struct AuthManager {
    account_path: PathBuf,
    sessions: RwLock<HashMap<String, SessionEntry>>,
    attempts: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn password_hash(password: &str, salt_hex: &str) -> Result<String, String> {
    let salt = hex::decode(salt_hex).map_err(|_| "账户盐值格式无效".to_string())?;
    let params = Params::new(15, 8, 3, 64).map_err(|_| "scrypt 参数初始化失败".to_string())?;
    let mut output = [0u8; 64];
    scrypt(password.as_bytes(), &salt, &params, &mut output)
        .map_err(|_| "密码哈希计算失败".to_string())?;
    Ok(hex::encode(output))
}

pub fn set_password(account_path: &Path, password: &str) -> Result<(), String> {
    let char_len = password.chars().count();
    if !(12..=200).contains(&char_len) {
        return Err("密码长度需为 12 到 200 个字符".to_string());
    }
    let mut salt_bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt_bytes);
    let salt = hex::encode(salt_bytes);
    let hash = password_hash(password, &salt)?;
    let record = AccountFile { salt, hash };
    atomic_write_json(account_path, &record).map_err(|e| format!("写入账户文件失败：{}", e))
}

pub fn extract_cookie(cookie_header: Option<&str>, name: &str) -> Option<String> {
    let header = cookie_header?;
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn generate_session_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[derive(Debug)]
pub enum LoginError {
    NotConfigured,
    RateLimited,
    InvalidPassword,
    Internal(String),
}

impl AuthManager {
    pub fn new(account_path: PathBuf) -> Self {
        Self {
            account_path,
            sessions: RwLock::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
        }
    }

    pub fn account_path(&self) -> &Path {
        &self.account_path
    }

    pub fn is_admin(&self, cookie_header: Option<&str>) -> bool {
        let Some(token) = extract_cookie(cookie_header, SESSION_COOKIE) else {
            return false;
        };
        let session = {
            let guard = self.sessions.read().unwrap_or_else(|e| e.into_inner());
            guard.get(&token).cloned()
        };
        let Some(entry) = session else {
            return false;
        };
        if entry.expires_at <= unix_now() {
            return false;
        }
        let Ok(account) = load_json_typed::<AccountFile>(&self.account_path) else {
            return false;
        };
        account.salt == entry.salt
    }

    fn check_rate_limit(&self, ip: IpAddr) -> bool {
        let mut guard = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let queue = guard.entry(ip).or_default();
        while let Some(&front) = queue.front() {
            if now.duration_since(front) >= RATE_LIMIT_WINDOW {
                queue.pop_front();
            } else {
                break;
            }
        }
        queue.len() < RATE_LIMIT_MAX_ATTEMPTS
    }

    fn record_failed_attempt(&self, ip: IpAddr) {
        let mut guard = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let queue = guard.entry(ip).or_default();
        while let Some(&front) = queue.front() {
            if now.duration_since(front) >= RATE_LIMIT_WINDOW {
                queue.pop_front();
            } else {
                break;
            }
        }
        queue.push_back(now);
        // Prevent unbounded growth of tracked IPs under distributed probing.
        if guard.len() > 4096 {
            guard.retain(|_, q| {
                q.back()
                    .map(|t| now.duration_since(*t) < RATE_LIMIT_WINDOW)
                    .unwrap_or(false)
            });
        }
    }

    /// Verifies credentials without holding any global write lock during scrypt hashing.
    pub async fn login(&self, ip: IpAddr, password: String) -> Result<String, LoginError> {
        if !self.account_path.is_file() {
            return Err(LoginError::NotConfigured);
        }
        if !self.check_rate_limit(ip) {
            return Err(LoginError::RateLimited);
        }
        let account = load_json_typed::<AccountFile>(&self.account_path)
            .map_err(|_| LoginError::NotConfigured)?;
        let expected_hash = account.hash.clone();
        let salt = account.salt.clone();

        let computed = tokio::task::spawn_blocking(move || password_hash(&password, &salt))
            .await
            .map_err(|e| LoginError::Internal(format!("后台校验异常：{}", e)))?
            .map_err(LoginError::Internal)?;

        let matched = computed.len() == expected_hash.len()
            && bool::from(computed.as_bytes().ct_eq(expected_hash.as_bytes()));
        if !matched {
            self.record_failed_attempt(ip);
            return Err(LoginError::InvalidPassword);
        }

        let now = unix_now();
        let token = generate_session_token();
        let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, entry| entry.expires_at > now);
        guard.insert(
            token.clone(),
            SessionEntry {
                expires_at: now + SESSION_TTL_SECS,
                salt: account.salt,
            },
        );
        Ok(token)
    }

    pub fn logout(&self, cookie_header: Option<&str>) {
        if let Some(token) = extract_cookie(cookie_header, SESSION_COOKIE) {
            let mut guard = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            guard.remove(&token);
        }
    }
}
