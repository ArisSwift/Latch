use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::{Condvar, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_PORT: u16 = 8443;
const PBKDF2_ROUNDS: u32 = 600_000;
const MAGIC: &[u8] = b"LATCH1\n";
const SALT_LEN: usize = 16;

pub fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn fmt_ago(ts: Option<i64>) -> String {
    let Some(ts) = ts else { return "never".to_string() };
    let diff = (now_epoch() - ts).max(0);
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86_400)
    }
}

pub fn home_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(v) = std::env::var("USERPROFILE") {
            if !v.is_empty() {
                return PathBuf::from(v);
            }
        }
        if let Ok(v) = std::env::var("HOME") {
            if !v.is_empty() {
                return PathBuf::from(v);
            }
        }
        std::env::temp_dir()
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(v) = std::env::var("HOME") {
            if !v.is_empty() {
                return PathBuf::from(v);
            }
        }
        std::env::temp_dir()
    }
}

#[cfg(target_os = "windows")]
fn default_data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("LOCALAPPDATA") {
        if !v.is_empty() {
            return PathBuf::from(v).join("Latch");
        }
    }
    if let Ok(v) = std::env::var("APPDATA") {
        if !v.is_empty() {
            return PathBuf::from(v).join("Latch");
        }
    }
    home_dir().join("AppData").join("Local").join("Latch")
}

#[cfg(target_os = "macos")]
fn default_data_dir() -> PathBuf {
    home_dir().join("Library").join("Application Support").join("Latch")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn default_data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("XDG_DATA_HOME") {
        if !v.is_empty() {
            return PathBuf::from(v).join("latch");
        }
    }
    home_dir().join(".local").join("share").join("latch")
}

#[cfg(not(any(unix, target_os = "windows")))]
fn default_data_dir() -> PathBuf {
    home_dir().join("latch")
}

pub fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("LATCH_HOME") {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    default_data_dir()
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Secret {
    pub id: String,
    pub name: String,
    pub value: String,
    #[serde(default = "default_group")]
    pub group: String,
    #[serde(default)]
    pub hits: u64,
    #[serde(default)]
    pub last_fetched: Option<i64>,
}

fn default_group() -> String {
    "apps".to_string()
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandRule {
    #[serde(default)]
    pub secret: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    pub token_hash: String,
    #[serde(default = "default_active")]
    pub status: String,
    #[serde(default)]
    pub calls_today: u64,
    #[serde(default)]
    pub calls_day: i64,
    #[serde(default)]
    pub last_seen: Option<i64>,
    #[serde(default)]
    pub command_rules: Vec<CommandRule>,
}

fn default_active() -> String {
    "active".to_string()
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_autoseal")]
    pub auto_seal_mins: u64,
    #[serde(default = "default_true")]
    pub auto_hide: bool,
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default = "default_events")]
    pub events: Vec<String>,
}

fn default_port() -> u16 {
    DEFAULT_PORT
}
fn default_autoseal() -> u64 {
    15
}
fn default_true() -> bool {
    true
}
fn default_events() -> Vec<String> {
    vec!["403 Blocked Hit".to_string(), "Token Rotated".to_string()]
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            port: default_port(),
            auto_seal_mins: default_autoseal(),
            auto_hide: true,
            webhook_url: String::new(),
            events: default_events(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub ts: i64,
    pub agent: String,
    pub secret: String,
    pub status: String,
    pub ms: u64,
    #[serde(default)]
    pub command: String,
}

struct PendingApproval {
    agent: String,
    secret: String,
    program: String,
    args: Vec<String>,
    created: i64,
    decision: Option<bool>,
    always: bool,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct VaultData {
    #[serde(default)]
    pub secrets: Vec<Secret>,
    #[serde(default)]
    pub agents: Vec<Agent>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub log: Vec<LogEntry>,
}

struct Inner {
    data: Option<VaultData>,
    key: Option<[u8; 32]>,
    ui_locked: bool,
    last_activity: i64,
    file_stamp: Option<SystemTime>,
    keystore_fallback: bool,
}

pub struct Core {
    dir: PathBuf,
    inner: Mutex<Inner>,
    pending: std::sync::Arc<(Mutex<HashMap<String, PendingApproval>>, Condvar)>,
}

#[derive(Debug)]
pub struct ServeError {
    pub status: u16,
    pub message: String,
}

impl ServeError {
    fn new(status: u16, message: &str) -> Self {
        Self { status, message: message.to_string() }
    }
}

fn vault_path(dir: &Path) -> PathBuf {
    dir.join("vault.enc")
}
fn keystore_path(dir: &Path) -> PathBuf {
    dir.join("keystore.key")
}
pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("config.json")
}
pub fn credential_path(dir: &Path, agent: &str) -> PathBuf {
    dir.join("agents").join(format!("{agent}.token"))
}

pub fn socket_path(dir: &Path) -> PathBuf {
    dir.join("latch.sock")
}

#[cfg(target_os = "linux")]
fn keyring_entry(dir: &Path) -> Result<keyring::Entry, String> {
    // one entry per vault directory, so tests and LATCH_HOME vaults can never
    // clobber the real vault's key
    keyring::Entry::new("latch", &format!("vault-key:{}", dir.display())).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn keyring_get_key(dir: &Path) -> Option<[u8; 32]> {
    let entry = keyring_entry(dir).ok()?;
    let pw = entry.get_password().ok()?;
    let bytes = hex::decode(pw.trim()).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Some(key)
}

#[cfg(target_os = "linux")]
fn keyring_delete_key(dir: &Path) {
    if let Ok(entry) = keyring_entry(dir) {
        let _ = entry.delete_credential();
    }
}

fn read_keystore_file(dir: &Path) -> Option<[u8; 32]> {
    let hexkey = fs::read_to_string(keystore_path(dir)).ok()?;
    let bytes = hex::decode(hexkey.trim()).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Some(key)
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut diff: u32 = (ab.len() ^ bb.len()) as u32;
    let max = ab.len().max(bb.len());
    for i in 0..max {
        let x = ab.get(i).copied().unwrap_or(0);
        let y = bb.get(i).copied().unwrap_or(0);
        diff |= (x ^ y) as u32;
    }
    diff == 0
}

pub fn read_port(dir: &Path) -> u16 {
    if let Ok(text) = fs::read_to_string(config_path(dir)) {
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            if let Some(p) = v.get("port").and_then(|p| p.as_u64()) {
                if (1..=65535).contains(&p) {
                    return p as u16;
                }
            }
        }
    }
    DEFAULT_PORT
}

fn write_port_config(dir: &Path, port: u16) {
    let _ = fs::create_dir_all(dir);
    let _ = fs::write(config_path(dir), format!("{{\"port\":{port}}}\n"));
}

fn random_bytes(n: usize) -> Vec<u8> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut buf = vec![0u8; n];
    SystemRandom::new()
        .fill(&mut buf)
        .expect("system random available");
    buf
}

fn derive_key(password: &str, salt: &[u8]) -> [u8; 32] {
    use ring::pbkdf2;
    let rounds = std::num::NonZeroU32::new(PBKDF2_ROUNDS).unwrap();
    let mut key = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        rounds,
        salt,
        password.as_bytes(),
        &mut key,
    );
    key
}

fn encrypt(key: &[u8; 32], salt: &[u8], data: &VaultData) -> Vec<u8> {
    use ring::aead;
    let plaintext = serde_json::to_vec(data).unwrap();
    let unbound = aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key).unwrap();
    let less_safe = aead::LessSafeKey::new(unbound);
    let mut nonce_bytes = [0u8; 12];
    nonce_bytes.copy_from_slice(&random_bytes(12));
    let nonce = aead::Nonce::assume_unique_for_key(nonce_bytes);
    let mut buf = plaintext;
    less_safe
        .seal_in_place_append_tag(nonce, aead::Aad::empty(), &mut buf)
        .unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&buf);
    out
}

fn decrypt(password_key: &[u8; 32], bytes: &[u8]) -> Result<(VaultData, Vec<u8>), String> {
    use ring::aead;
    if !bytes.starts_with(MAGIC) {
        return Err("not a latch vault file".to_string());
    }
    let rest = &bytes[MAGIC.len()..];
    if rest.len() < SALT_LEN + 12 {
        return Err("vault file truncated".to_string());
    }
    let salt = rest[..SALT_LEN].to_vec();
    let nonce_bytes: [u8; 12] = rest[SALT_LEN..SALT_LEN + 12].try_into().unwrap();
    let mut buf = rest[SALT_LEN + 12..].to_vec();
    let unbound = aead::UnboundKey::new(&aead::CHACHA20_POLY1305, password_key)
        .map_err(|_| "bad key".to_string())?;
    let less_safe = aead::LessSafeKey::new(unbound);
    let nonce = aead::Nonce::assume_unique_for_key(nonce_bytes);
    let plaintext = less_safe
        .open_in_place(nonce, aead::Aad::empty(), &mut buf)
        .map_err(|_| "wrong password".to_string())?;
    let data: VaultData =
        serde_json::from_slice(plaintext).map_err(|e| format!("vault data corrupt: {e}"))?;
    Ok((data, salt))
}

fn token_hash(token: &str) -> String {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    hex::encode(h.finalize())
}

fn new_token() -> String {
    format!("ltc_agent_{}", hex::encode(random_bytes(24)))
}

fn new_id() -> String {
    hex::encode(random_bytes(8))
}

fn mask(value: &str) -> String {
    // Mockup style: recognisable prefix, twenty bullets, last three chars.
    // Prefix runs through the second separator in the first nine chars when
    // there are two (sk-proj-, sk-ant-, ha_tok_), through the first when there
    // is one (ghp_), else the first six chars (JWTs). Telegram-shaped values
    // (digits, colon, secret) keep six digits, a few bullets, the colon,
    // more bullets, and the last two chars, exactly as the mockup drew them.
    let chars: Vec<char> = value.chars().collect();
    let len = chars.len();
    if len <= 12 {
        return "•".repeat(20);
    }
    if let Some(colon) = chars.iter().position(|&c| c == ':') {
        if (6..=12).contains(&colon) && chars[..colon].iter().all(|c| c.is_ascii_digit()) {
            let head: String = chars[..6].iter().collect();
            let tail: String = chars[len - 2..].iter().collect();
            let before = "•".repeat(colon - 6);
            let after = "•".repeat(20usize.saturating_sub(colon - 6));
            return format!("{head}{before}:{after}{tail}");
        }
    }
    let seps: Vec<usize> = chars
        .iter()
        .enumerate()
        .take(9)
        .filter(|(_, c)| **c == '-' || **c == '_')
        .map(|(i, _)| i)
        .collect();
    let mut prefix_len = if seps.len() >= 2 {
        seps[1] + 1
    } else if seps.len() == 1 {
        seps[0] + 1
    } else {
        6
    };
    if prefix_len > len.saturating_sub(4) {
        prefix_len = len.saturating_sub(4);
    }
    let head: String = chars[..prefix_len].iter().collect();
    let tail: String = chars[len - 3..].iter().collect();
    format!("{head}{}{tail}", "•".repeat(20))
}

fn masked_token(token: &str) -> String {
    // Mockup style: ltc_agent_ plus the first four of the random part,
    // twelve bullets, last three chars.
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 17 {
        return "•".repeat(12);
    }
    let head: String = chars[..14].iter().collect();
    let tail: String = chars[chars.len() - 3..].iter().collect();
    format!("{head}{}{tail}", "•".repeat(12))
}

fn glob_match(pattern: &str, text: &str) -> bool {
    // * matches any sequence, everything else is literal. Greedy scan with
    // backtracking to the last star, plenty for short patterns.
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut retry) = (usize::MAX, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            retry = ti;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            retry += 1;
            ti = retry;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn program_basename(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

fn command_allowed(agent: &Agent, secret_name: &str, program: &str, args: &[String]) -> bool {
    let base = program_basename(program);
    agent.command_rules.iter().any(|rule| {
        if !rule.secret.is_empty() && rule.secret != secret_name {
            return false;
        }
        if rule.program != program && program_basename(&rule.program) != base {
            return false;
        }
        if !rule.args.is_empty()
            && (rule.args.len() != args.len()
                || rule.args.iter().zip(args.iter()).any(|(pat, arg)| !glob_match(pat, arg)))
        {
            return false;
        }
        if let Some(host) = &rule.host {
            let prefix = host.strip_suffix('*').unwrap_or(host.as_str());
            if !args.iter().any(|a| a.starts_with(prefix)) {
                return false;
            }
        }
        true
    })
}

fn base64_encode(data: &[u8], url_safe: bool) -> String {
    const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let alphabet = if url_safe { URL } else { STD };
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(alphabet[((n >> 18) & 63) as usize] as char);
        out.push(alphabet[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { alphabet[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { alphabet[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn secret_forms(secret: &str) -> Vec<String> {
    let bytes = secret.as_bytes();
    let std_b64 = base64_encode(bytes, false);
    let url_b64 = base64_encode(bytes, true);
    let hex_lower: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let hex_upper: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    let pct = |upper: bool| {
        let mut s = String::new();
        for b in bytes {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => s.push(*b as char),
                _ => s.push_str(&if upper { format!("%{b:02X}") } else { format!("%{b:02x}") }),
            }
        }
        s
    };
    let mut forms = vec![
        secret.to_string(),
        std_b64.clone(),
        std_b64.trim_end_matches('=').to_string(),
        url_b64.clone(),
        url_b64.trim_end_matches('=').to_string(),
        hex_lower,
        hex_upper,
        pct(true),
        pct(false),
    ];
    forms.retain(|f| !f.is_empty());
    forms.dedup();
    forms
}

fn scrub_whitespace_split(text: &str, needle: &str) -> String {
    let hay: Vec<char> = text.chars().collect();
    let want: Vec<char> = needle.chars().collect();
    if want.len() < 4 || hay.len() < want.len() {
        return text.to_string();
    }
    let mut out = String::new();
    let mut i = 0usize;
    while i < hay.len() {
        let mut j = i;
        let mut k = 0usize;
        let mut ok = true;
        while k < want.len() {
            if k > 0 {
                while j < hay.len() && hay[j].is_whitespace() {
                    j += 1;
                }
            }
            if j >= hay.len() || hay[j] != want[k] {
                ok = false;
                break;
            }
            j += 1;
            k += 1;
        }
        if ok {
            out.push_str("[REDACTED]");
            i = j;
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

pub fn scrub_secret_forms(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    let forms = secret_forms(secret);
    let mut out = text.to_string();
    for form in &forms {
        out = out.replace(form.as_str(), "[REDACTED]");
    }
    for form in &forms {
        out = scrub_whitespace_split(&out, form);
    }
    out
}

fn write_restricted(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|e| format!("write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

impl Core {
    pub fn new(dir: PathBuf) -> Self {
        let core = Self {
            dir,
            pending: std::sync::Arc::new((Mutex::new(HashMap::new()), Condvar::new())),
            inner: Mutex::new(Inner {
                data: None,
                key: None,
                ui_locked: true,
                last_activity: now_epoch(),
                file_stamp: None,
                keystore_fallback: false,
            }),
        };
        core.load_with_keystore();
        core
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn exists(&self) -> bool {
        vault_path(&self.dir).exists()
    }

    pub fn serving(&self) -> bool {
        self.inner.lock().unwrap().data.is_some()
    }

    pub fn ui_locked(&self) -> bool {
        self.inner.lock().unwrap().ui_locked
    }

    pub fn port(&self) -> u16 {
        if let Some(data) = self.inner.lock().unwrap().data.as_ref() {
            data.settings.port
        } else {
            read_port(&self.dir)
        }
    }

    fn read_vault_bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(vault_path(&self.dir)).map_err(|e| format!("read vault: {e}"))
    }

    fn load_with_keystore(&self) {
        let Ok(bytes) = self.read_vault_bytes() else {
            return;
        };
        // Latch is file-only by design: the private keystore file is the
        // normal store and no system wallet is consulted for writing. The
        // keyring is read one last time only to rescue a key migrated there
        // by an older build back into the file.
        if let Some(key) = read_keystore_file(&self.dir) {
            if let Ok((data, _)) = decrypt(&key, &bytes) {
                let mut inner = self.inner.lock().unwrap();
                inner.data = Some(data);
                inner.key = Some(key);
                inner.ui_locked = true;
                inner.file_stamp = self.file_stamp();
                inner.keystore_fallback = true;
                return;
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(key) = keyring_get_key(&self.dir) {
            if let Ok((data, _)) = decrypt(&key, &bytes) {
                let verified = write_restricted(&keystore_path(&self.dir), &hex::encode(key)).is_ok()
                    && read_keystore_file(&self.dir)
                        .map(|k| k == key && decrypt(&k, &bytes).is_ok())
                        .unwrap_or(false);
                if verified {
                    keyring_delete_key(&self.dir);
                }
                let mut inner = self.inner.lock().unwrap();
                inner.data = Some(data);
                inner.key = Some(key);
                inner.ui_locked = true;
                inner.file_stamp = self.file_stamp();
                inner.keystore_fallback = true;
            }
        }
    }

    fn file_stamp(&self) -> Option<SystemTime> {
        fs::metadata(vault_path(&self.dir)).and_then(|m| m.modified()).ok()
    }

    /// Another latch process (usually the CLI) may have rewritten the vault file.
    /// If its stamp differs from what we loaded or last saved, reload it with our key.
    fn reload_if_changed(&self, inner: &mut Inner) {
        let Some(key) = inner.key else { return };
        let Some(stamp) = self.file_stamp() else { return };
        if inner.file_stamp == Some(stamp) {
            return;
        }
        let Ok(bytes) = self.read_vault_bytes() else { return };
        if let Ok((data, _)) = decrypt(&key, &bytes) {
            inner.data = Some(data);
            inner.file_stamp = Some(stamp);
        }
    }

    fn save_locked(&self, inner: &mut Inner) -> Result<(), String> {
        let (Some(data), Some(key)) = (&inner.data, &inner.key) else {
            return Err("vault is locked".to_string());
        };
        // keep the salt stable: reuse the one already in the file when present
        let salt = match self.read_vault_bytes() {
            Ok(bytes) if bytes.starts_with(MAGIC) && bytes.len() >= MAGIC.len() + SALT_LEN => {
                bytes[MAGIC.len()..MAGIC.len() + SALT_LEN].to_vec()
            }
            _ => random_bytes(SALT_LEN),
        };
        let encrypted = encrypt(key, &salt, data);
        fs::create_dir_all(&self.dir).map_err(|e| format!("create data dir: {e}"))?;
        let tmp = self.dir.join("vault.enc.tmp");
        fs::write(&tmp, &encrypted).map_err(|e| format!("write vault: {e}"))?;
        fs::rename(&tmp, vault_path(&self.dir)).map_err(|e| format!("store vault: {e}"))?;
        inner.file_stamp = self.file_stamp();
        Ok(())
    }

    fn save(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        self.save_locked(&mut inner)
    }

    fn write_keystore(&self, key: &[u8; 32]) -> Result<(), String> {
        write_restricted(&keystore_path(&self.dir), &hex::encode(key))?;
        self.inner.lock().unwrap().keystore_fallback = true;
        Ok(())
    }

    pub fn setup(&self, password: &str) -> Result<(), String> {
        if self.exists() {
            return Err("vault already exists".to_string());
        }
        if password.chars().count() < 8 {
            return Err("password must be at least 8 characters".to_string());
        }
        let salt = random_bytes(SALT_LEN);
        let key = derive_key(password, &salt);
        let data = VaultData::default();
        let encrypted = encrypt(&key, &salt, &data);
        fs::create_dir_all(&self.dir).map_err(|e| format!("create data dir: {e}"))?;
        fs::write(vault_path(&self.dir), &encrypted).map_err(|e| format!("write vault: {e}"))?;
        write_port_config(&self.dir, DEFAULT_PORT);
        self.write_keystore(&key)?;
        let mut inner = self.inner.lock().unwrap();
        inner.data = Some(data);
        inner.key = Some(key);
        inner.ui_locked = false;
        inner.last_activity = now_epoch();
        inner.file_stamp = self.file_stamp();
        Ok(())
    }

    pub fn unlock(&self, password: &str) -> Result<(), String> {
        if !self.exists() {
            return Err("no vault yet, set one up first".to_string());
        }
        let bytes = self.read_vault_bytes()?;
        let rest = &bytes[MAGIC.len()..];
        if rest.len() < SALT_LEN {
            return Err("vault file truncated".to_string());
        }
        let salt = &rest[..SALT_LEN];
        let key = derive_key(password, salt);
        let (data, _) = decrypt(&key, &bytes)?;
        self.write_keystore(&key).unwrap_or(());
        let mut inner = self.inner.lock().unwrap();
        inner.data = Some(data);
        inner.key = Some(key);
        inner.ui_locked = false;
        inner.last_activity = now_epoch();
        inner.file_stamp = self.file_stamp();
        Ok(())
    }

    pub fn lock_ui(&self) {
        self.inner.lock().unwrap().ui_locked = true;
    }

    pub fn backup_to(&self, dest: &Path) -> Result<PathBuf, String> {
        let src = vault_path(&self.dir);
        if !src.exists() {
            return Err("no vault to back up yet; set one up first".to_string());
        }
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| format!("create backup folder: {e}"))?;
            }
        }
        fs::copy(&src, dest).map_err(|e| format!("write backup: {e}"))?;
        Ok(dest.to_path_buf())
    }

    pub fn restore_from(&self, src: &Path, confirmed: bool) -> Result<(), String> {
        if !confirmed {
            return Err("restore cancelled".to_string());
        }
        let bytes = fs::read(src).map_err(|e| format!("read backup: {e}"))?;
        if !bytes.starts_with(MAGIC) || bytes.len() < MAGIC.len() + SALT_LEN + 12 + 16 {
            return Err("that file is not a latch vault backup".to_string());
        }
        fs::create_dir_all(&self.dir).map_err(|e| format!("create data dir: {e}"))?;
        let current = vault_path(&self.dir);
        if current.exists() {
            let bak = self.dir.join("vault.enc.bak");
            fs::copy(&current, &bak).map_err(|e| format!("write safety copy: {e}"))?;
        }
        let tmp = self.dir.join("vault.enc.restore-tmp");
        fs::write(&tmp, &bytes).map_err(|e| format!("write restored vault: {e}"))?;
        fs::rename(&tmp, &current).map_err(|e| format!("store restored vault: {e}"))?;
        write_port_config(&self.dir, DEFAULT_PORT);
        {
            let mut inner = self.inner.lock().unwrap();
            inner.data = None;
            inner.key = None;
            inner.ui_locked = true;
            inner.file_stamp = self.file_stamp();
            inner.keystore_fallback = false;
        }
        Ok(())
    }

    fn maybe_auto_seal(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.ui_locked {
            return;
        }
        let Some(data) = &inner.data else { return };
        let mins = data.settings.auto_seal_mins;
        if mins > 0 && now_epoch() - inner.last_activity > (mins as i64) * 60 {
            inner.ui_locked = true;
        }
    }

    fn require_unlocked(&self) -> Result<(), String> {
        self.maybe_auto_seal();
        let mut inner = self.inner.lock().unwrap();
        if inner.ui_locked || inner.data.is_none() {
            return Err("locked".to_string());
        }
        inner.last_activity = now_epoch();
        Ok(())
    }

    fn today_number(&self) -> i64 {
        now_epoch().div_euclid(86_400)
    }

    fn rollover(agent: &mut Agent, today: i64) {
        if agent.calls_day != today {
            agent.calls_day = today;
            agent.calls_today = 0;
        }
    }

    pub fn snapshot(&self) -> Value {
        self.maybe_auto_seal();
        let mut inner = self.inner.lock().unwrap();
        self.reload_if_changed(&mut inner);
        inner.last_activity = now_epoch();
        let ui_locked_now = inner.ui_locked;
        let fallback_now = inner.keystore_fallback;
        let today = self.today_number();
        let Some(data) = inner.data.as_mut() else {
            return json!({
                "exists": self.exists(),
                "uiLocked": true,
                "serving": false,
                "needsSetup": !self.exists(),
                "needsAgent": false,
                "keystoreFallback": self.exists(),
                "pendingApprovals": [],
                "port": read_port(&self.dir),
                "secrets": [],
                "agents": [],
                "settings": {"port": read_port(&self.dir), "autoSealMins": 15, "autoHide": true, "webhookUrl": "", "events": []},
                "log": []
            });
        };
        for a in data.agents.iter_mut() {
            Self::rollover(a, today);
        }
        let secrets: Vec<Value> = data
            .secrets
            .iter()
            .map(|s| {
                let consumers: Vec<String> = data
                    .agents
                    .iter()
                    .filter(|a| a.scopes.contains(&s.name))
                    .map(|a| a.name.clone())
                    .collect();
                json!({
                    "id": s.id,
                    "name": s.name,
                    "masked": mask(&s.value),
                    "group": s.group,
                    "consumers": consumers,
                    "hits": s.hits,
                    "lastFetched": fmt_ago(s.last_fetched),
                })
            })
            .collect();
        let agents: Vec<Value> = data
            .agents
            .iter()
            .map(|a| {
                let fp: String = a.token_hash.chars().take(6).collect();
                let masked = fs::read_to_string(credential_path(&self.dir, &a.name))
                    .map(|t| masked_token(t.trim()))
                    .unwrap_or_else(|_| format!("token fingerprint {fp}"));
                json!({
                    "id": a.id,
                    "name": a.name,
                    "role": a.role,
                    "scopes": a.scopes,
                    "status": a.status,
                    "masked": masked,
                    "fingerprint": fp,
                    "commandRules": a.command_rules,
                    "callsToday": a.calls_today,
                    "lastSeen": fmt_ago(a.last_seen),
                })
            })
            .collect();
        let st = &data.settings;
        let log: Vec<Value> = data
            .log
            .iter()
            .rev()
            .take(20)
            .map(|e| {
                json!({
                    "agent": e.agent,
                    "secret": e.secret,
                    "status": e.status,
                    "ms": e.ms,
                    "command": e.command,
                    "when": fmt_ago(Some(e.ts)),
                })
            })
            .collect();
        json!({
            "exists": true,
            "uiLocked": ui_locked_now,
            "serving": true,
            "needsSetup": false,
            "needsAgent": data.agents.is_empty(),
            "keystoreFallback": fallback_now,
            "pendingApprovals": self.pending_approvals(),
            "port": st.port,
            "secrets": secrets,
            "agents": agents,
            "settings": {
                "port": st.port,
                "autoSealMins": st.auto_seal_mins,
                "autoHide": st.auto_hide,
                "webhookUrl": st.webhook_url,
                "events": st.events,
            },
            "log": log,
        })
    }

    pub fn pending_approvals(&self) -> Vec<Value> {
        let map = self.pending.0.lock().unwrap();
        let mut out: Vec<Value> = map
            .iter()
            .map(|(id, p)| {
                let mut cmd = p.program.clone();
                if !p.args.is_empty() {
                    cmd.push(' ');
                    cmd.push_str(&p.args.join(" "));
                }
                json!({
                    "id": id,
                    "agent": p.agent,
                    "secret": p.secret,
                    "command": cmd,
                    "created": fmt_ago(Some(p.created)),
                })
            })
            .collect();
        out.sort_by(|a, b| a.get("id").and_then(|v| v.as_str()).cmp(&b.get("id").and_then(|v| v.as_str())));
        out
    }

    pub fn decide_pending(&self, id: &str, approve: bool, always: bool) -> Result<(), String> {
        // deliberately not gated on the UI being unlocked: deciding from the
        // desktop notification is the owner present at their own session,
        // the same trust level as the tray emergency pause
        let (lock, cvar) = &*self.pending;
        let mut map = lock.lock().unwrap();
        let Some(entry) = map.get_mut(id) else {
            return Err("no such pending approval".to_string());
        };
        entry.decision = Some(approve);
        entry.always = always && approve;
        cvar.notify_all();
        Ok(())
    }

    fn await_command_approval(
        &self,
        agent_name: &str,
        secret_name: &str,
        command: &(String, Vec<String>),
    ) -> Result<(), ServeError> {
        let (program, args) = command;
        let mut cmd_text = program.clone();
        if !args.is_empty() {
            cmd_text.push(' ');
            cmd_text.push_str(&args.join(" "));
        }
        let id = new_id();
        {
            let (lock, _) = &*self.pending;
            let mut map = lock.lock().unwrap();
            map.insert(
                id.clone(),
                PendingApproval {
                    agent: agent_name.to_string(),
                    secret: secret_name.to_string(),
                    program: program.clone(),
                    args: args.clone(),
                    created: now_epoch(),
                    decision: None,
                    always: false,
                },
            );
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        let outcome: Option<(bool, bool)> = {
            let (lock, cvar) = &*self.pending;
            let mut map = lock.lock().unwrap();
            loop {
                let decided = map.get(&id).and_then(|p| p.decision.map(|d| (d, p.always)));
                if decided.is_some() {
                    break decided;
                }
                let now = std::time::Instant::now();
                if now >= deadline {
                    break None;
                }
                let (m, _) = cvar.wait_timeout(map, deadline - now).unwrap();
                map = m;
            }
        };
        {
            let (lock, _) = &*self.pending;
            lock.lock().unwrap().remove(&id);
        }
        match outcome {
            Some((true, always)) => {
                {
                    let mut inner = self.inner.lock().unwrap();
                    self.reload_if_changed(&mut inner);
                    if let Some(data) = inner.data.as_mut() {
                        if always {
                            if let Some(agent) = data.agents.iter_mut().find(|a| a.name == agent_name) {
                                let rule = CommandRule {
                                    secret: secret_name.to_string(),
                                    program: program.clone(),
                                    args: args.clone(),
                                    host: None,
                                };
                                if !agent.command_rules.contains(&rule) {
                                    agent.command_rules.push(rule);
                                }
                            }
                        }
                        Self::record_log(
                            data,
                            agent_name,
                            secret_name,
                            if always { "Approved Always" } else { "Approved Once" },
                            1,
                            &cmd_text,
                        );
                    }
                }
                let _ = self.save();
                Ok(())
            }
            other => {
                let timed_out = other.is_none();
                {
                    let mut inner = self.inner.lock().unwrap();
                    self.reload_if_changed(&mut inner);
                    if let Some(data) = inner.data.as_mut() {
                        Self::record_log(
                            data,
                            agent_name,
                            secret_name,
                            if timed_out { "403 Approval Timeout" } else { "403 Approval Denied" },
                            1,
                            &cmd_text,
                        );
                    }
                }
                let _ = self.save();
                Err(ServeError::new(
                    403,
                    if timed_out {
                        "approval timed out after 2 minutes; command denied"
                    } else {
                        "command approval denied"
                    },
                ))
            }
        }
    }

    fn record_log(data: &mut VaultData, agent: &str, secret: &str, status: &str, ms: u64, command: &str) {
        let secret_value = data
            .secrets
            .iter()
            .find(|s| s.name == secret)
            .map(|s| s.value.clone());
        let scrub = |t: &str| match &secret_value {
            Some(v) => scrub_secret_forms(t, v),
            None => t.to_string(),
        };
        data.log.push(LogEntry {
            ts: now_epoch(),
            agent: scrub(agent),
            secret: scrub(secret),
            status: scrub(status),
            ms,
            command: scrub(command),
        });
        if data.log.len() > 200 {
            let drop = data.log.len() - 200;
            data.log.drain(..drop);
        }
    }

    fn fire_webhook(&self, event: &str, fields: Value) {
        let (url, enabled, secret_value) = {
            let inner = self.inner.lock().unwrap();
            match &inner.data {
                Some(data) => {
                    let value = fields
                        .get("secret")
                        .and_then(|v| v.as_str())
                        .and_then(|name| data.secrets.iter().find(|s| s.name == name).map(|s| s.value.clone()));
                    (
                        data.settings.webhook_url.clone(),
                        data.settings.events.iter().any(|e| e == event),
                        value,
                    )
                }
                None => (String::new(), false, None),
            }
        };
        if url.is_empty() || !enabled {
            return;
        }
        let event = event.to_string();
        std::thread::spawn(move || {
            let mut body = fields.clone();
            if let Some(obj) = body.as_object_mut() {
                obj.insert("event".to_string(), json!(event));
                obj.insert("vault".to_string(), json!("latch"));
            }
            let agent = ureq::Agent::new_with_config(
                ureq::Agent::config_builder()
                    .timeout_global(Some(std::time::Duration::from_secs(5)))
                    .build(),
            );
            let body_text = body.to_string();
            let body_text = match &secret_value {
                Some(v) => scrub_secret_forms(&body_text, v),
                None => body_text,
            };
            let _ = agent
                .post(&url)
                .header("Content-Type", "application/json")
                .send(body_text);
        });
    }

    fn find_agent_mut<'a>(data: &'a mut VaultData, id: &str) -> Option<&'a mut Agent> {
        data.agents.iter_mut().find(|a| a.id == id)
    }

    pub fn reveal_secret(&self, name: &str) -> Result<String, String> {
        self.require_unlocked()?;
        let inner = self.inner.lock().unwrap();
        let data = inner.data.as_ref().ok_or("locked")?;
        data.secrets
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.value.clone())
            .ok_or_else(|| "no such secret".to_string())
    }

    pub fn add_secret(&self, name: &str, value: &str, group: &str) -> Result<Value, String> {
        self.require_unlocked()?;
        let name = name.trim().to_uppercase();
        if name.is_empty() {
            return Err("secret name required".to_string());
        }
        if value.is_empty() {
            return Err("secret value required".to_string());
        }
        let group = match group {
            "agents" | "apps" | "webhooks" => group.to_string(),
            _ => "apps".to_string(),
        };
        {
            let mut inner = self.inner.lock().unwrap();
            let data = inner.data.as_mut().ok_or("locked")?;
            if data.secrets.iter().any(|s| s.name == name) {
                return Err(format!("{name} already exists"));
            }
            data.secrets.push(Secret {
                id: new_id(),
                name,
                value: value.to_string(),
                group,
                hits: 0,
                last_fetched: None,
            });
        }
        self.save()?;
        Ok(self.snapshot())
    }

    pub fn delete_secret(&self, name: &str) -> Result<Value, String> {
        self.require_unlocked()?;
        {
            let mut inner = self.inner.lock().unwrap();
            let data = inner.data.as_mut().ok_or("locked")?;
            let before = data.secrets.len();
            data.secrets.retain(|s| s.name != name);
            if data.secrets.len() == before {
                return Err("no such secret".to_string());
            }
            for a in data.agents.iter_mut() {
                a.scopes.retain(|s| s != name);
            }
        }
        self.save()?;
        Ok(self.snapshot())
    }

    fn validate_scopes(data: &VaultData, scopes: &[String]) -> Result<Vec<String>, String> {
        let known: HashSet<&str> = data.secrets.iter().map(|s| s.name.as_str()).collect();
        let mut out: Vec<String> = Vec::new();
        for s in scopes {
            if !known.contains(s.as_str()) {
                return Err(format!("unknown secret {s}"));
            }
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
        // an agent may exist before any keys do, scopes can be granted later
        Ok(out)
    }

    fn validate_rules(&self, scopes: &[String], rules: Vec<CommandRule>) -> Result<Vec<CommandRule>, String> {
        let mut out = Vec::new();
        for rule in rules {
            let program = rule.program.trim().to_string();
            if program.is_empty() {
                return Err("allowlist rule needs a program".to_string());
            }
            if !rule.secret.is_empty() && !scopes.contains(&rule.secret) {
                return Err(format!("allowlist rule names secret {} which this agent cannot read yet", rule.secret));
            }
            out.push(CommandRule { program, ..rule });
        }
        Ok(out)
    }

    pub fn create_agent(
        &self,
        name: &str,
        role: &str,
        scopes: Vec<String>,
        command_rules: Vec<CommandRule>,
    ) -> Result<Value, String> {
        self.require_unlocked()?;
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("agent name required".to_string());
        }
        let token = new_token();
        {
            let mut inner = self.inner.lock().unwrap();
            let data = inner.data.as_mut().ok_or("locked")?;
            if data
                .agents
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(&name))
            {
                return Err(format!("{name} already exists"));
            }
            let scopes = Self::validate_scopes(data, &scopes)?;
            let today = self.today_number();
            let command_rules = self.validate_rules(&scopes, command_rules)?;
            data.agents.push(Agent {
                id: new_id(),
                name: name.clone(),
                role: role.trim().to_string(),
                scopes,
                token_hash: token_hash(&token),
                status: "active".to_string(),
                calls_today: 0,
                calls_day: today,
                last_seen: None,
                command_rules,
            });
        }
        self.save()?;
        write_restricted(&credential_path(&self.dir, &name), &token)?;
        Ok(self.snapshot())
    }

    pub fn edit_agent(
        &self,
        id: &str,
        name: &str,
        role: &str,
        scopes: Vec<String>,
        command_rules: Vec<CommandRule>,
    ) -> Result<Value, String> {
        self.require_unlocked()?;
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("agent name required".to_string());
        }
        let old_name;
        {
            let mut inner = self.inner.lock().unwrap();
            let data = inner.data.as_mut().ok_or("locked")?;
            if data
                .agents
                .iter()
                .any(|a| a.id != id && a.name.eq_ignore_ascii_case(&name))
            {
                return Err(format!("{name} already exists"));
            }
            let scopes = Self::validate_scopes(data, &scopes)?;
            let Some(agent) = Self::find_agent_mut(data, id) else {
                return Err("no such agent".to_string());
            };
            let command_rules = self.validate_rules(&scopes, command_rules)?;
            old_name = agent.name.clone();
            agent.name = name.clone();
            agent.role = role.trim().to_string();
            agent.scopes = scopes;
            agent.command_rules = command_rules;
        }
        self.save()?;
        if old_name != name {
            let old = credential_path(&self.dir, &old_name);
            if old.exists() {
                let _ = fs::rename(&old, credential_path(&self.dir, &name));
            }
        }
        Ok(self.snapshot())
    }

    pub fn add_command_rule(&self, agent_name: &str, rule: CommandRule) -> Result<(), String> {
        self.require_unlocked()?;
        let mut inner = self.inner.lock().unwrap();
        let data = inner.data.as_mut().ok_or("locked")?;
        if rule.program.trim().is_empty() {
            return Err("allowlist rule needs a program".to_string());
        }
        if !data.secrets.iter().any(|s| s.name == rule.secret) {
            return Err(format!("no such secret {}", rule.secret));
        }
        let Some(agent) = data.agents.iter_mut().find(|a| a.name == agent_name) else {
            return Err(format!("no agent named {agent_name}"));
        };
        if !agent.scopes.contains(&rule.secret) {
            return Err(format!("{agent_name} cannot read {} yet; allow it in the agent Edit screen first", rule.secret));
        }
        if !agent.command_rules.contains(&rule) {
            agent.command_rules.push(rule);
        }
        drop(inner);
        self.save()
    }

    pub fn list_command_rules(&self, agent_name: &str, secret_name: &str) -> Result<Vec<CommandRule>, String> {
        self.require_unlocked()?;
        let inner = self.inner.lock().unwrap();
        let data = inner.data.as_ref().ok_or("locked")?;
        let Some(agent) = data.agents.iter().find(|a| a.name == agent_name) else {
            return Err(format!("no agent named {agent_name}"));
        };
        Ok(agent
            .command_rules
            .iter()
            .filter(|r| r.secret.is_empty() || r.secret == secret_name)
            .cloned()
            .collect())
    }

    pub fn agent_action(&self, id: &str, action: &str) -> Result<Value, String> {
        self.require_unlocked()?;
        let mut rotated_token: Option<String> = None;
        let agent_name: String;
        {
            let mut inner = self.inner.lock().unwrap();
            let data = inner.data.as_mut().ok_or("locked")?;
            let Some(agent) = Self::find_agent_mut(data, id) else {
                return Err("no such agent".to_string());
            };
            agent_name = agent.name.clone();
            match action {
                "pause" => agent.status = "paused".to_string(),
                "resume" => agent.status = "active".to_string(),
                "rotate" => {
                    let token = new_token();
                    agent.token_hash = token_hash(&token);
                    rotated_token = Some(token);
                }
                _ => return Err(format!("unknown action {action}")),
            }
        }
        self.save()?;
        if let Some(token) = rotated_token {
            write_restricted(&credential_path(&self.dir, &agent_name), &token)?;
            self.fire_webhook("Token Rotated", json!({"agent": agent_name}));
        }
        Ok(self.snapshot())
    }

    pub fn reveal_token(&self, id: &str) -> Result<Value, String> {
        self.require_unlocked()?;
        let name = {
            let inner = self.inner.lock().unwrap();
            let data = inner.data.as_ref().ok_or("locked")?;
            data.agents
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.name.clone())
                .ok_or_else(|| "no such agent".to_string())?
        };
        let token = fs::read_to_string(credential_path(&self.dir, &name))
            .map(|t| t.trim().to_string())
            .map_err(|_| "token credential file missing; rotate this agent to issue a new one".to_string())?;
        if token.is_empty() {
            return Err("token credential file missing; rotate this agent to issue a new one".to_string());
        }
        Ok(json!({"id": id, "token": token}))
    }

    pub fn connect_agent(&self, id: &str, client: &str) -> Result<Value, String> {
        self.require_unlocked()?;
        let (name, had_credential) = {
            let inner = self.inner.lock().unwrap();
            let data = inner.data.as_ref().ok_or("locked")?;
            let Some(agent) = data.agents.iter().find(|a| a.id == id) else {
                return Err("no such agent".to_string());
            };
            (agent.name.clone(), credential_path(&self.dir, &agent.name).exists())
        };
        if !had_credential {
            // credential was lost (or predates this build): mint a fresh token once here,
            // the only place a token is ever generated outside create and rotate
            let token = new_token();
            {
                let mut inner = self.inner.lock().unwrap();
                let data = inner.data.as_mut().ok_or("locked")?;
                let Some(agent) = Self::find_agent_mut(data, id) else {
                    return Err("no such agent".to_string());
                };
                agent.token_hash = token_hash(&token);
            }
            self.save()?;
            write_restricted(&credential_path(&self.dir, &name), &token)?;
        }
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "latch".to_string());
        let snippet = json!({
            "mcp": {
                "latch": {
                    "type": "local",
                    "command": [exe.clone(), "mcp", "--agent", name.clone()],
                    "enabled": true
                }
            }
        })
        .to_string();
        let note = self.write_client_config(client, &name, &exe);
        Ok(json!({"ok": true, "snippet": snippet, "note": note}))
    }

    fn write_client_config(&self, client: &str, agent: &str, exe: &str) -> String {
        let home = home_dir();
        let merge_into = |path: PathBuf, key: &str, value: Value| -> String {
            let mut root = fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .unwrap_or_else(|| json!({}));
            if !root.is_object() {
                root = json!({});
            }
            let obj = root.as_object_mut().unwrap();
            let section = obj.entry(key.to_string()).or_insert_with(|| json!({}));
            if !section.is_object() {
                *section = json!({});
            }
            section
                .as_object_mut()
                .unwrap()
                .insert("latch".to_string(), value);
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&path, serde_json::to_string_pretty(&root).unwrap()) {
                Ok(()) => format!("Wrote {} config for {}. No token in this file.", client, agent),
                Err(e) => format!("Snippet ready for {} (could not write {}: {})", client, path.display(), e),
            }
        };
        match client {
            "OpenCode" => merge_into(
                home.join(".config/opencode/opencode.json"),
                "mcp",
                json!({"type": "local", "command": [exe, "mcp", "--agent", agent], "enabled": true}),
            ),
            "Claude" => merge_into(
                home.join(".claude.json"),
                "mcpServers",
                json!({"command": exe, "args": ["mcp", "--agent", agent]}),
            ),
            _ => {
                let path = self.dir.join("mcp").join(format!("{agent}.json"));
                let snippet = json!({"mcp": {"latch": {"command": exe, "args": ["mcp", "--agent", agent]}}});
                match write_restricted(&path, &serde_json::to_string_pretty(&snippet).unwrap()) {
                    Ok(()) => format!("Saved snippet for {} at {}. No token in this file.", agent, path.display()),
                    Err(e) => format!("Snippet ready for {} ({})", agent, e),
                }
            }
        }
    }

    pub fn save_settings(&self, payload: &Value) -> Result<Value, String> {
        self.require_unlocked()?;
        let port = payload.get("port").and_then(|v| v.as_u64()).unwrap_or(DEFAULT_PORT as u64);
        if !(1..=65535).contains(&port) {
            return Err("port out of range".to_string());
        }
        let auto_seal = payload.get("autoSealMins").and_then(|v| v.as_u64()).unwrap_or(15);
        let auto_hide = payload.get("autoHide").and_then(|v| v.as_bool()).unwrap_or(true);
        let webhook_url = payload
            .get("webhookUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let events: Vec<String> = payload
            .get("events")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|e| e.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        {
            let mut inner = self.inner.lock().unwrap();
            let data = inner.data.as_mut().ok_or("locked")?;
            data.settings.port = port as u16;
            data.settings.auto_seal_mins = auto_seal;
            data.settings.auto_hide = auto_hide;
            data.settings.webhook_url = webhook_url;
            data.settings.events = events;
        }
        write_port_config(&self.dir, port as u16);
        self.save()?;
        Ok(self.snapshot())
    }

    pub fn kill_switch(&self) -> Result<Value, String> {
        self.require_unlocked()?;
        self.pause_all_agents()
    }

    /// Tray emergency pause: trusted local UI, works even while the vault UI is sealed.
    pub fn pause_all_agents(&self) -> Result<Value, String> {
        {
            let mut inner = self.inner.lock().unwrap();
            let data = inner.data.as_mut().ok_or("locked")?;
            for a in data.agents.iter_mut() {
                a.status = "paused".to_string();
            }
        }
        self.save()?;
        Ok(self.snapshot())
    }

    /// CLI use only: local command line user with keystore access counts as the owner.
    pub fn force_unlock_ui_for_cli(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.data.is_some() {
            inner.ui_locked = false;
            inner.last_activity = now_epoch();
        }
    }

    pub fn test_webhook(&self) -> Result<Value, String> {
        self.require_unlocked()?;
        let url = {
            let inner = self.inner.lock().unwrap();
            inner
                .data
                .as_ref()
                .map(|d| d.settings.webhook_url.clone())
                .unwrap_or_default()
        };
        if url.is_empty() {
            return Err("no webhook URL set".to_string());
        }
        let start = std::time::Instant::now();
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_global(Some(std::time::Duration::from_secs(5)))
                .build(),
        );
        let resp = agent
            .post(&url)
            .header("Content-Type", "application/json")
            .send(json!({"event": "ping", "vault": "latch"}).to_string());
        let ms = start.elapsed().as_millis() as u64;
        match resp {
            Ok(r) => Ok(json!({"ok": true, "status": r.status().as_u16(), "ms": ms})),
            Err(ureq::Error::StatusCode(code)) => Ok(json!({"ok": true, "status": code, "ms": ms})),
            Err(e) => Err(format!("webhook failed: {e}")),
        }
    }

    pub fn test_serve(&self) -> Result<Value, String> {
        self.require_unlocked()?;
        let (agent_id, agent_name, secret_name) = {
            let inner = self.inner.lock().unwrap();
            let data = inner.data.as_ref().ok_or("locked")?;
            let Some(agent) = data.agents.iter().find(|a| a.status == "active") else {
                return Err("no active agent to test with".to_string());
            };
            let Some(secret) = agent
                .scopes
                .iter()
                .find_map(|n| data.secrets.iter().find(|s| &s.name == n))
            else {
                return Err("active agent has no readable secret".to_string());
            };
            (agent.id.clone(), agent.name.clone(), secret.name.clone())
        };
        let _ = agent_id;
        let start = std::time::Instant::now();
        // go through the real serve path by token hash lookup: cheaper to fake the
        // agent record round trip with the internal recorder below
        let result = self.serve_get_by_agent_name(&agent_name, &secret_name, None, false);
        let ms = start.elapsed().as_millis() as u64;
        match result {
            Ok(_) => Ok(json!({
                "status": 200,
                "ms": ms.max(1),
                "body": format!("{{\"key\":\"{}\",\"served_to\":\"{}\"}}", secret_name, agent_name),
            })),
            Err(e) => Err(e.message),
        }
    }

    fn serve_get_by_agent_name(
        &self,
        agent_name: &str,
        secret_name: &str,
        command: Option<(String, Vec<String>)>,
        enforce: bool,
    ) -> Result<String, ServeError> {
        let cmd_text = match &command {
            Some((program, args)) => {
                if args.is_empty() {
                    program.clone()
                } else {
                    format!("{} {}", program, args.join(" "))
                }
            }
            None => String::new(),
        };
        // phase 1: paused and out-of-scope refuse right away, no prompt
        let need_approval = {
            let mut inner = self.inner.lock().unwrap();
            self.reload_if_changed(&mut inner);
            let Some(data) = inner.data.as_mut() else {
                return Err(ServeError::new(423, "vault locked"));
            };
            let today = self.today_number();
            let (status, in_scope, allowed) = {
                let Some(agent) = data.agents.iter_mut().find(|a| a.name == agent_name) else {
                    return Err(ServeError::new(401, "unknown agent"));
                };
                Self::rollover(agent, today);
                let allowed = if !enforce {
                    true
                } else {
                    match &command {
                        Some((program, args)) => command_allowed(agent, secret_name, program, args),
                        None => false,
                    }
                };
                (
                    agent.status.clone(),
                    agent.scopes.iter().any(|s| s == secret_name),
                    allowed,
                )
            };
            if status != "active" {
                Self::record_log(data, agent_name, secret_name, "403 Paused", 1, &cmd_text);
                return Err(ServeError::new(403, "agent paused"));
            }
            if !in_scope {
                Self::record_log(data, agent_name, secret_name, "403 Forbidden", 1, &cmd_text);
                return Err(ServeError::new(403, "agent may not read this secret"));
            }
            enforce && !allowed
        };
        if need_approval {
            let Some(cmd) = &command else {
                {
                    let mut inner = self.inner.lock().unwrap();
                    self.reload_if_changed(&mut inner);
                    if let Some(data) = inner.data.as_mut() {
                        Self::record_log(data, agent_name, secret_name, "403 Command Denied", 1, &cmd_text);
                    }
                }
                let _ = self.save();
                return Err(ServeError::new(403, "command required to fetch a secret"));
            };
            self.await_command_approval(agent_name, secret_name, cmd)?;
        }
        // phase 2: re-check under a fresh lock, then serve
        let mut inner = self.inner.lock().unwrap();
        self.reload_if_changed(&mut inner);
        let Some(data) = inner.data.as_mut() else {
            return Err(ServeError::new(423, "vault locked"));
        };
        let today = self.today_number();
        let (status, in_scope) = {
            let Some(agent) = data.agents.iter_mut().find(|a| a.name == agent_name) else {
                return Err(ServeError::new(401, "unknown agent"));
            };
            Self::rollover(agent, today);
            (
                agent.status.clone(),
                agent.scopes.iter().any(|s| s == secret_name),
            )
        };
        if status != "active" {
            Self::record_log(data, agent_name, secret_name, "403 Paused", 1, &cmd_text);
            return Err(ServeError::new(403, "agent paused"));
        }
        if !in_scope {
            Self::record_log(data, agent_name, secret_name, "403 Forbidden", 1, &cmd_text);
            return Err(ServeError::new(403, "agent may not read this secret"));
        }
        let Some(secret) = data.secrets.iter_mut().find(|s| s.name == secret_name) else {
            Self::record_log(data, agent_name, secret_name, "404 Not Found", 1, &cmd_text);
            return Err(ServeError::new(404, "no such secret"));
        };
        secret.hits += 1;
        secret.last_fetched = Some(now_epoch());
        let value = secret.value.clone();
        Self::record_log(data, agent_name, secret_name, "200 OK", 1, &cmd_text);
        if let Some(agent) = data.agents.iter_mut().find(|a| a.name == agent_name) {
            agent.calls_today += 1;
            agent.last_seen = Some(now_epoch());
        }
        drop(inner);
        let _ = self.save();
        Ok(value)
    }

    fn auth_agent(data: &VaultData, token: &str) -> Result<String, ServeError> {
        if token.is_empty() {
            return Err(ServeError::new(401, "missing bearer token"));
        }
        let hash = token_hash(token);
        match data.agents.iter().find(|a| constant_time_eq(&a.token_hash, &hash)) {
            Some(agent) => Ok(agent.name.clone()),
            None => Err(ServeError::new(401, "invalid token")),
        }
    }

    pub fn token_is_valid(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        self.reload_if_changed(&mut inner);
        let Some(data) = inner.data.as_ref() else { return false };
        let hash = token_hash(token);
        data.agents.iter().any(|a| constant_time_eq(&a.token_hash, &hash))
    }

    pub fn serve_list(&self, token: &str) -> Result<Value, ServeError> {
        let mut inner = self.inner.lock().unwrap();
        self.reload_if_changed(&mut inner);
        let Some(data) = inner.data.as_mut() else {
            return Err(ServeError::new(423, "vault locked"));
        };
        let agent_name = Self::auth_agent(data, token)?;
        let today = self.today_number();
        let (status, scopes) = {
            let agent = data.agents.iter_mut().find(|a| a.name == agent_name).unwrap();
            Self::rollover(agent, today);
            (agent.status.clone(), agent.scopes.clone())
        };
        if status != "active" {
            Self::record_log(data, &agent_name, "*", "403 Paused", 1, "");
            return Err(ServeError::new(403, "agent paused"));
        }
        let secrets: Vec<Value> = data
            .secrets
            .iter()
            .filter(|s| scopes.contains(&s.name))
            .map(|s| {
                json!({
                    "name": s.name,
                    "group": s.group,
                    "hits": s.hits,
                    "lastFetched": fmt_ago(s.last_fetched),
                })
            })
            .collect();
        Ok(json!({"secrets": secrets, "agent": agent_name}))
    }

    pub fn serve_get(
        &self,
        token: &str,
        secret_name: &str,
        started_ms: u64,
        command: Option<(String, Vec<String>)>,
    ) -> Result<Value, ServeError> {
        let agent_name = {
            let mut inner = self.inner.lock().unwrap();
            self.reload_if_changed(&mut inner);
            let Some(data) = inner.data.as_ref() else {
                return Err(ServeError::new(423, "vault locked"));
            };
            Self::auth_agent(data, token)?
        };
        let start = std::time::Instant::now();
        let value = self.serve_get_by_agent_name(&agent_name, secret_name, command, true)?;
        let ms = started_ms.max(start.elapsed().as_millis() as u64).max(1);
        let _ = ms;
        let mut inner = self.inner.lock().unwrap();
        if let Some(data) = inner.data.as_mut() {
            if let Some(entry) = data.log.iter_mut().rev().find(|e| e.agent == agent_name && e.secret == secret_name) {
                entry.ms = ms;
            }
        }
        drop(inner);
        let _ = self.save();
        Ok(json!({"key": secret_name, "value": value, "served_to": agent_name}))
    }

    pub fn log_serve_failure(&self, agent: &str, secret: &str, status: &str, code: u16) {
        {
            let mut inner = self.inner.lock().unwrap();
            self.reload_if_changed(&mut inner);
            if let Some(data) = inner.data.as_mut() {
                Self::record_log(data, agent, secret, status, 1, "");
            }
        }
        let _ = self.save();
        if code == 403 {
            self.fire_webhook(
                "403 Blocked Hit",
                json!({"agent": agent, "secret": secret, "status": status}),
            );
        }
    }

    pub fn handle_action(&self, action: &str, payload: &Value) -> Result<Value, String> {
        let get_str = |key: &str| payload.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
        match action {
            "getState" => Ok(self.snapshot()),
            "setup" => {
                self.setup(&get_str("password"))?;
                Ok(self.snapshot())
            }
            "unlock" => {
                self.unlock(&get_str("password"))?;
                Ok(self.snapshot())
            }
            "lockUi" => {
                self.lock_ui();
                Ok(self.snapshot())
            }
            "revealSecret" => {
                let value = self.reveal_secret(&get_str("name"))?;
                Ok(json!({"name": get_str("name"), "value": value}))
            }
            "addSecret" => self.add_secret(&get_str("name"), &get_str("value"), &get_str("group")),
            "deleteSecret" => self.delete_secret(&get_str("name")),
            "createAgent" => {
                let scopes = payload
                    .get("scopes")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                let rules = payload
                    .get("commandRules")
                    .and_then(|v| serde_json::from_value::<Vec<CommandRule>>(v.clone()).ok())
                    .unwrap_or_default();
                self.create_agent(&get_str("name"), &get_str("role"), scopes, rules)
            }
            "editAgent" => {
                let scopes = payload
                    .get("scopes")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                let rules = payload
                    .get("commandRules")
                    .and_then(|v| serde_json::from_value::<Vec<CommandRule>>(v.clone()).ok())
                    .unwrap_or_default();
                self.edit_agent(&get_str("id"), &get_str("name"), &get_str("role"), scopes, rules)
            }
            "agentAction" => self.agent_action(&get_str("id"), &get_str("action")),
            "revealToken" => self.reveal_token(&get_str("id")),
            "approvePending" => {
                let always = payload.get("always").and_then(|v| v.as_bool()).unwrap_or(false);
                self.decide_pending(&get_str("id"), true, always)?;
                Ok(self.snapshot())
            }
            "denyPending" => {
                self.decide_pending(&get_str("id"), false, false)?;
                Ok(self.snapshot())
            }
            "connectAgent" => self.connect_agent(&get_str("id"), &get_str("client")),
            "saveSettings" => self.save_settings(payload),
            "restartListener" => Ok(json!({"ok": true, "port": self.port()})),
            "testWebhook" => self.test_webhook(),
            "testServe" => self.test_serve(),
            "killSwitch" => self.kill_switch(),
            "backupVault" => {
                let dest = PathBuf::from(get_str("path"));
                if dest.as_os_str().is_empty() {
                    return Err("backup path required".to_string());
                }
                let written = self.backup_to(&dest)?;
                Ok(json!({"ok": true, "path": written.to_string_lossy()}))
            }
            _ => Err(format!("unknown action {action}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{credential_path, mask, masked_token, Core};
    use std::sync::Arc;

    fn bullets(n: usize) -> String {
        "•".repeat(n)
    }

    #[test]
    fn secret_mask_matches_mockup_prefixes() {
        assert_eq!(mask("sk-proj-84Kf92mXpL03qRz77aBnW19cE4"), format!("sk-proj-{}cE4", bullets(20)));
        assert_eq!(mask("sk-ant-api03-99LmPq21xV88zK4aT7"), format!("sk-ant-{}aT7", bullets(20)));
        assert_eq!(mask("ghp_72QxLm90pZrT44vBnK81wXy2"), format!("ghp_{}Xy2", bullets(20)));
        assert_eq!(mask("ha_tok_55LmQp92xZ11vBnK88rT3"), format!("ha_tok_{}rT3", bullets(20)));
        assert_eq!(mask("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.k92"), format!("eyJhbG{}k92", bullets(20)));
    }

    #[test]
    fn secret_mask_matches_mockup_telegram_shape() {
        assert_eq!(
            mask("7192837465:AAH8xK2pLm90qZrT44vB"),
            format!("719283{}:{}{}", bullets(4), bullets(16), "vB")
        );
    }

    #[test]
    fn token_mask_matches_mockup() {
        assert_eq!(
            masked_token("ltc_agent_99f2a81c44b0e912d4aC"),
            format!("ltc_agent_99f2{}4aC", bullets(12))
        );
    }

    fn wait_for_pending(core: &Core) -> String {
        for _ in 0..200 {
            let list = core.pending_approvals();
            if let Some(p) = list.first() {
                let rendered = p.to_string();
                assert!(!rendered.contains("sk-secret-value"), "pending view must never carry the value");
                return p.get("id").and_then(|v| v.as_str()).unwrap().to_string();
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no pending approval appeared");
    }

    #[test]
    fn pending_approval_once_always_and_deny() {
        let dir = std::env::temp_dir().join(format!("latch-approval-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let core = Arc::new(Core::new(dir.clone()));
        core.setup("test-password-123").unwrap();
        core.add_secret("MY_KEY", "sk-secret-value-1234567890", "apps").unwrap();
        core.create_agent("agent1", "", vec!["MY_KEY".to_string()], Vec::new()).unwrap();
        let token = std::fs::read_to_string(credential_path(&dir, "agent1")).unwrap().trim().to_string();

        // approve once: runs, but asks again next time
        let c1 = core.clone();
        let t1 = token.clone();
        let h1 = std::thread::spawn(move || {
            c1.serve_get(&t1, "MY_KEY", 0, Some(("printf".to_string(), vec!["hello".to_string()])))
        });
        let id1 = wait_for_pending(&core);
        core.lock_ui();
        core.decide_pending(&id1, true, false).unwrap();
        let v1 = h1.join().unwrap().unwrap();
        assert_eq!(v1.get("value").and_then(|v| v.as_str()), Some("sk-secret-value-1234567890"));

        // approve always: remembered, third call needs no prompt
        let c2 = core.clone();
        let t2 = token.clone();
        let h2 = std::thread::spawn(move || {
            c2.serve_get(&t2, "MY_KEY", 0, Some(("printf".to_string(), vec!["hello".to_string()])))
        });
        let id2 = wait_for_pending(&core);
        core.decide_pending(&id2, true, true).unwrap();
        assert!(h2.join().unwrap().is_ok());
        core.unlock("test-password-123").unwrap();
        assert_eq!(core.list_command_rules("agent1", "MY_KEY").unwrap().len(), 1);
        assert!(core
            .serve_get(&token, "MY_KEY", 0, Some(("printf".to_string(), vec!["hello".to_string()])))
            .is_ok());

        // deny: refused, and logged as a denial
        let c3 = core.clone();
        let t3 = token.clone();
        let h3 = std::thread::spawn(move || {
            c3.serve_get(&t3, "MY_KEY", 0, Some(("printf".to_string(), vec!["bye".to_string()])))
        });
        let id3 = wait_for_pending(&core);
        core.decide_pending(&id3, false, false).unwrap();
        let denied = h3.join().unwrap().unwrap_err();
        assert_eq!(denied.status, 403);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
