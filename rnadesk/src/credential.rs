//! Where rnadesk keeps the API credential.
//!
//! `rnacli` and `rnatui` both call `Settings::new`, which reads the
//! `API_KEY` environment variable. This module uses that same variable.
//! It does not introduce another name. A launch uses the environment value
//! when it is set. When it is absent, the saved destination decides the
//! rest: `shell` keeps the rc-file behavior, `file` reads `api_key` from
//! `~/.config/rnadesk/conf.yaml`, and `keyring` reads the login keyring.
//! Saving writes back to that destination only. The yaml file records the
//! choice and, for the file destination, the secret. The keyring and shell
//! destinations leave `api_key` out of the yaml.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// Environment variable `rnacli` and `rnatui` read for the API credential.
pub const ENV_VAR: &str = "API_KEY";

/// Secret Service / login keychain item. The account is [`ENV_VAR`].
pub const KEYRING_SERVICE: &str = "rnadesk";

/// Where an update writes the credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// `export API_KEY=...` in the rc files this account actually uses.
    Shell,
    /// `~/.config/rnadesk/conf.yaml`.
    File,
    /// Login keyring unlocked at login. Linux uses the Secret Service
    /// default collection. macOS uses the login keychain.
    Keyring,
}

/// Credential found at startup, without logging the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct Loaded {
    pub api_key: Option<String>,
    pub api_url: String,
    pub destination: Option<Store>,
    /// Set when the keyring was selected and could not be read. Never a secret.
    pub error: Option<String>,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Loaded")
            .field("api_key", &self.api_key.as_ref().map(|_| "redacted"))
            .field("api_url", &self.api_url)
            .field("destination", &self.destination)
            .field("error", &self.error)
            .finish()
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Conf {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
}

impl std::fmt::Debug for Conf {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Conf")
            .field("destination", &self.destination)
            .field("api_key", &self.api_key.as_ref().map(|_| "redacted"))
            .finish()
    }
}

pub fn home_dir() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set".to_string())
}

pub fn conf_path(home: &Path) -> PathBuf {
    home.join(".config/rnadesk/conf.yaml")
}

/// Read `API_KEY` the way `Settings::new` does. When that variable is
/// unset, use the saved destination: the yaml `api_key` for a file, the
/// login keyring for a keyring, and nothing extra for a shell rc file.
pub fn resolve() -> Loaded {
    match home_dir() {
        Ok(home) => resolve_at(&home),
        Err(_) => resolve_at(Path::new("/nonexistent")),
    }
}

pub fn resolve_at(home: &Path) -> Loaded {
    let file = read_conf(&conf_path(home));
    let destination = file.destination.as_deref().and_then(parse_store);
    let (env_key, api_url) = match rnaapi::config::Settings::new() {
        Ok(settings) => {
            return Loaded {
                api_key: Some(settings.api_key),
                api_url: settings.api_url,
                destination,
                error: None,
            };
        }
        Err(rnaapi::errors::NaApiError::APIKeyInvalid(_)) => {
            (None, api_url_from_env())
        }
        Err(_) => (nonempty(std::env::var(ENV_VAR).ok()), api_url_from_env()),
    };
    if let Some(api_key) = env_key {
        return Loaded {
            api_key: Some(api_key),
            api_url,
            destination,
            error: None,
        };
    }
    let keyring_key = if destination == Some(Store::Keyring) {
        read_keyring()
    } else {
        Err(String::new())
    };
    let (api_key, error) =
        pick_saved_key(destination, file.api_key, keyring_key);
    Loaded {
        api_key,
        api_url,
        destination,
        error,
    }
}

/// Choose the saved secret. A keyring destination never reads `file_key`.
fn pick_saved_key(
    destination: Option<Store>, file_key: Option<String>,
    keyring_key: Result<String, String>,
) -> (Option<String>, Option<String>) {
    match destination {
        Some(Store::Keyring) => match keyring_key {
            Ok(key) => (nonempty(Some(key)), None),
            Err(error) => (None, Some(error)),
        },
        _ => (nonempty(file_key), None),
    }
}

fn api_url_from_env() -> String {
    match std::env::var("API_ADDRESS") {
        Ok(address) if !address.is_empty() => address,
        _ => rnaapi::config::Settings::API_ADDRESS.to_string(),
    }
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

fn parse_store(value: &str) -> Option<Store> {
    match value {
        "shell" => Some(Store::Shell),
        "file" => Some(Store::File),
        "keyring" => Some(Store::Keyring),
        _ => None,
    }
}

fn store_name(store: Store) -> &'static str {
    match store {
        Store::Shell => "shell",
        Store::File => "file",
        Store::Keyring => "keyring",
    }
}

/// Write the credential to the destination Dennis chose.
///
/// Shell writes `export API_KEY=` into each rc file this account uses,
/// replacing an existing export of that variable instead of appending
/// another one. The file destination writes `api_key` in the yaml. The
/// keyring destination writes the secret only to the login keyring. The
/// yaml file records the destination either way, and it does not contain
/// the secret for shell or keyring. A locked or missing keyring returns
/// an error and does not write a plaintext file.
pub fn save(
    home: &Path, login_shell: &str, api_key: &str, store: Store,
) -> Result<(), String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err("Enter the API key".to_string());
    }
    if key.contains('\0') {
        return Err("API key is not valid".to_string());
    }
    match store {
        Store::Shell => {
            let files = shell_rc_files(home, login_shell);
            if files.is_empty() {
                return Err(
                    "No shell startup file is used by this account".to_string()
                );
            }
            for path in &files {
                write_rc(path, key)?;
            }
            write_conf(home, &conf_for(Store::Shell, key))?;
        }
        Store::File => {
            write_conf(home, &conf_for(Store::File, key))?;
        }
        Store::Keyring => {
            write_keyring(key)?;
            write_conf(home, &conf_for(Store::Keyring, key))?;
        }
    }
    Ok(())
}

/// Yaml record for a destination. Only the file store keeps the secret.
fn conf_for(store: Store, key: &str) -> Conf {
    Conf {
        destination: Some(store_name(store).to_string()),
        api_key: match store {
            Store::File => Some(key.to_string()),
            Store::Shell | Store::Keyring => None,
        },
    }
}

/// Make this process see the key that was just saved.
pub fn export_process_key(api_key: &str) {
    unsafe { std::env::set_var(ENV_VAR, api_key) }
}

fn read_keyring() -> Result<String, String> {
    keyring_call(|| {
        let entry = keyring::Entry::new(KEYRING_SERVICE, ENV_VAR)
            .map_err(keyring_failure)?;
        match entry.get_password() {
            Ok(secret) => nonempty(Some(secret)).ok_or_else(|| {
                "No API key is stored in the login keyring.".to_string()
            }),
            Err(err) => Err(keyring_failure(err)),
        }
    })
}

fn write_keyring(api_key: &str) -> Result<(), String> {
    let secret = api_key.to_string();
    keyring_call(move || {
        let entry = keyring::Entry::new(KEYRING_SERVICE, ENV_VAR)
            .map_err(keyring_failure)?;
        entry.set_password(&secret).map_err(keyring_failure)
    })
}

/// Secret Service calls block, and they stall if they run on the async
/// runtime thread. A plain thread keeps that work off the UI runtime.
fn keyring_call<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    match std::thread::Builder::new()
        .name("rnadesk-keyring".to_string())
        .spawn(work)
    {
        Ok(handle) => match handle.join() {
            Ok(result) => result,
            Err(_) => Err("The login keyring is not available.".to_string()),
        },
        Err(_) => Err("The login keyring is not available.".to_string()),
    }
}

/// Fixed sentences. The keyring error text is not shown, so a secret that
/// a store attached to an error cannot reach the popup.
fn keyring_failure(err: keyring::Error) -> String {
    let detail = match &err {
        keyring::Error::PlatformFailure(inner)
        | keyring::Error::NoStorageAccess(inner) => inner.to_string(),
        _ => String::new(),
    };
    let lower = detail.to_ascii_lowercase();
    if lower.contains("lock") || lower.contains("prompt") {
        "The login keyring is locked. Unlock it and try again.".to_string()
    } else if matches!(err, keyring::Error::NoEntry) {
        "No API key is stored in the login keyring.".to_string()
    } else {
        "The login keyring is not available.".to_string()
    }
}

/// Login shell from the passwd entry, then `$SHELL`.
pub fn login_shell_name() -> String {
    if let Some(name) = passwd_shell() {
        return name;
    }
    std::env::var("SHELL")
        .ok()
        .as_deref()
        .map(shell_name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "sh".to_string())
}

fn passwd_shell() -> Option<String> {
    let user = std::env::var("USER").ok()?;
    let output = Command::new("getent")
        .args(["passwd", &user])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let shell = text.trim().rsplit(':').next()?;
    let name = shell_name(shell);
    if name.is_empty() { None } else { Some(name) }
}

fn shell_name(login_shell: &str) -> String {
    Path::new(login_shell)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(login_shell)
        .trim_start_matches('-')
        .to_string()
}

/// Rc files this account's login shell actually reads.
///
/// `.zshrc` is included for zsh, and also when that file is already present.
/// `.bashrc` is included for bash, and also when that file is already present.
/// `.profile` and `.bash_profile` are included only when that shell reads
/// them. Missing secondary files are not created.
pub fn shell_rc_files(home: &Path, login_shell: &str) -> Vec<PathBuf> {
    let name = shell_name(login_shell);
    let mut files = Vec::new();

    let zshrc = home.join(".zshrc");
    if name == "zsh" || zshrc.is_file() {
        push_unique(&mut files, zshrc);
    }
    let bashrc = home.join(".bashrc");
    if name == "bash" || bashrc.is_file() {
        push_unique(&mut files, bashrc);
    }

    if name == "zsh" {
        for extra in [".zshenv", ".zprofile", ".zlogin"] {
            let path = home.join(extra);
            if path.is_file() {
                push_unique(&mut files, path);
            }
        }
    }

    if name == "bash" {
        let bash_profile = home.join(".bash_profile");
        let bash_login = home.join(".bash_login");
        let profile = home.join(".profile");
        if bash_profile.is_file() {
            push_unique(&mut files, bash_profile);
        } else if bash_login.is_file() {
            push_unique(&mut files, bash_login);
        } else if profile.is_file() {
            push_unique(&mut files, profile);
        }
    }

    if matches!(name.as_str(), "sh" | "dash" | "ash") {
        // Login sh reads ~/.profile and does not read bash or zsh rc files.
        push_unique(&mut files, home.join(".profile"));
    }

    if matches!(name.as_str(), "ksh" | "mksh" | "ksh93" | "pdksh") {
        let kshrc = home.join(".kshrc");
        if kshrc.is_file() {
            push_unique(&mut files, kshrc);
        }
        let profile = home.join(".profile");
        if profile.is_file()
            || !files.iter().any(|path| path.ends_with(".kshrc"))
        {
            push_unique(&mut files, profile);
        }
    }

    let fish = home.join(".config/fish/config.fish");
    if name == "fish" || fish.is_file() {
        push_unique(&mut files, fish);
    }

    files
}

fn push_unique(files: &mut Vec<PathBuf>, path: PathBuf) {
    if !files.iter().any(|have| have == &path) {
        files.push(path);
    }
}

fn write_rc(path: &Path, api_key: &str) -> Result<(), String> {
    let fish = path.ends_with("config.fish");
    let line = if fish {
        format!("set -gx {ENV_VAR} {}", shell_single_quote(api_key))
    } else {
        format!("export {ENV_VAR}={}", shell_single_quote(api_key))
    };
    let current = if path.exists() {
        std::fs::read_to_string(path)
            .map_err(|err| format!("reading {}: {err}", path.display()))?
    } else {
        String::new()
    };
    let updated = if fish {
        upsert_assignment(&current, &line, |trimmed| {
            is_fish_set(trimmed, ENV_VAR)
        })
    } else {
        upsert_assignment(&current, &line, |trimmed| {
            is_export(trimmed, ENV_VAR)
        })
    };
    let mode = existing_mode(path).unwrap_or(0o644);
    atomic_write(path, updated.as_bytes(), mode)
}

fn is_export(trimmed: &str, var: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("export") else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(|ch: char| ch.is_whitespace()) else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix(var) else {
        return false;
    };
    rest.trim_start().starts_with('=')
}

fn is_fish_set(trimmed: &str, var: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("set") else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(|ch: char| ch.is_whitespace()) else {
        return false;
    };
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("-gx")
        .or_else(|| rest.strip_prefix("-xg"))
        .or_else(|| rest.strip_prefix("-x"))
        .unwrap_or(rest);
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix(var) else {
        return false;
    };
    rest.is_empty() || rest.starts_with(|ch: char| ch.is_whitespace())
}

/// Replace every active assignment of `line`'s variable with one assignment
/// where the first one stood. Commented lines stay. A missing assignment is
/// appended once.
fn upsert_assignment(
    contents: &str, line: &str, matches: impl Fn(&str) -> bool,
) -> String {
    let newline = if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = String::new();
    let mut replaced = false;
    if contents.is_empty() {
        out.push_str(line);
        out.push_str(newline);
        return out;
    }
    for original in contents.split_inclusive('\n') {
        let logical = original.trim_end_matches(['\n', '\r']);
        if matches(logical.trim()) {
            if !replaced {
                out.push_str(line);
                out.push_str(newline);
                replaced = true;
            }
            continue;
        }
        out.push_str(original);
    }
    if !replaced {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str(line);
        out.push_str(newline);
    }
    out
}

fn shell_single_quote(value: &str) -> String {
    let mut out = String::from("'");
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn read_conf(path: &Path) -> Conf {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Conf::default();
    };
    serde_yaml::from_str(&text).unwrap_or_default()
}

fn write_conf(home: &Path, conf: &Conf) -> Result<(), String> {
    let dir = home.join(".config/rnadesk");
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("creating {}: {err}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|err| {
                format!("permissions on {}: {err}", dir.display())
            })?;
    }
    let text = encode_conf(conf)?;
    atomic_write(&dir.join("conf.yaml"), text.as_bytes(), 0o600)
}

/// A one-line yaml document the desktop launcher can read back.
/// `serde_yaml` parses it before it is written, so the file stays valid.
fn encode_conf(conf: &Conf) -> Result<String, String> {
    let mut text = String::new();
    if let Some(destination) = &conf.destination {
        if parse_store(destination).is_none() {
            return Err("could not store the save location".to_string());
        }
        text.push_str("destination: ");
        text.push_str(destination);
        text.push('\n');
    }
    if let Some(api_key) = &conf.api_key {
        text.push_str("api_key: ");
        text.push_str(&yaml_double_quote(api_key));
        text.push('\n');
    }
    let parsed: Conf = serde_yaml::from_str(&text)
        .map_err(|_| "could not store the config file".to_string())?;
    if parsed.destination != conf.destination || parsed.api_key != conf.api_key
    {
        return Err("could not store the config file".to_string());
    }
    Ok(text)
}

fn yaml_double_quote(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn existing_mode(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return std::fs::metadata(path)
            .ok()
            .map(|meta| meta.permissions().mode() & 0o777);
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("creating {}: {err}", parent.display()))?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|err| format!("writing {}: {err}", tmp.display()))?;
        file.write_all(bytes)
            .map_err(|err| format!("writing {}: {err}", tmp.display()))?;
    }
    std::fs::rename(&tmp, path)
        .map_err(|err| format!("writing {}: {err}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvGuard {
        api_key: Option<std::ffi::OsString>,
        api_address: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set(api_key: Option<&str>, api_address: Option<&str>) -> Self {
            let previous = Self {
                api_key: std::env::var_os(ENV_VAR),
                api_address: std::env::var_os("API_ADDRESS"),
            };
            set_var(ENV_VAR, api_key);
            set_var("API_ADDRESS", api_address);
            previous
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            set_os(ENV_VAR, self.api_key.as_deref());
            set_os("API_ADDRESS", self.api_address.as_deref());
        }
    }

    fn set_var(key: &str, value: Option<&str>) {
        match value {
            Some(value) => unsafe { std::env::set_var(key, value) },
            None => unsafe { std::env::remove_var(key) },
        }
    }

    fn set_os(key: &str, value: Option<&std::ffi::OsStr>) {
        match value {
            Some(value) => unsafe { std::env::set_var(key, value) },
            None => unsafe { std::env::remove_var(key) },
        }
    }

    fn temp_home(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "rnadesk-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("temp home");
        path
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, b"").expect("touch");
    }

    #[test]
    fn zsh_account_updates_zshrc_and_existing_bashrc_only() {
        let home = temp_home("zsh");
        std::fs::write(
            home.join(".zshrc"),
            "# export API_KEY='stale'\nexport API_KEY='old'\n# export API_KEY='' # testing\nexport PATH=/tmp\n",
        )
        .unwrap();
        std::fs::write(
            home.join(".bashrc"),
            "export API_KEY='old'\nexport API_KEY='older'\n",
        )
        .unwrap();
        std::fs::write(home.join(".profile"), "export PATH=/kept\n").unwrap();
        let files = shell_rc_files(&home, "/usr/bin/zsh");
        assert_eq!(files, vec![home.join(".zshrc"), home.join(".bashrc")]);
        save(&home, "zsh", "new-key", Store::Shell).unwrap();
        let zshrc = std::fs::read_to_string(home.join(".zshrc")).unwrap();
        assert_eq!(
            zshrc,
            "# export API_KEY='stale'\nexport API_KEY='new-key'\n# export API_KEY='' # testing\nexport PATH=/tmp\n"
        );
        assert_eq!(
            zshrc
                .lines()
                .filter(|line| line.starts_with("export API_KEY="))
                .count(),
            1
        );
        let bashrc = std::fs::read_to_string(home.join(".bashrc")).unwrap();
        assert_eq!(bashrc, "export API_KEY='new-key'\n");
        assert_eq!(
            std::fs::read_to_string(home.join(".profile")).unwrap(),
            "export PATH=/kept\n"
        );
        let yaml = std::fs::read_to_string(conf_path(&home)).unwrap();
        assert_eq!(yaml, "destination: shell\n");
        assert!(!yaml.contains("new-key"));
        let _guard = ENV_LOCK.lock().expect("env lock");
        let _env = EnvGuard::set(None, None);
        let loaded = resolve_at(&home);
        assert!(loaded.api_key.is_none());
        assert_eq!(loaded.destination, Some(Store::Shell));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn second_shell_save_replaces_the_same_export() {
        let home = temp_home("twice");
        touch(&home.join(".zshrc"));
        save(&home, "zsh", "first", Store::Shell).unwrap();
        save(&home, "zsh", "second", Store::Shell).unwrap();
        let zshrc = std::fs::read_to_string(home.join(".zshrc")).unwrap();
        assert_eq!(zshrc, "export API_KEY='second'\n");
        assert_eq!(zshrc.matches("export API_KEY=").count(), 1);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn quote_in_the_key_is_shell_quoted() {
        let home = temp_home("quote");
        touch(&home.join(".zshrc"));
        save(&home, "zsh", "a'b$c", Store::Shell).unwrap();
        let zshrc = std::fs::read_to_string(home.join(".zshrc")).unwrap();
        assert_eq!(zshrc, "export API_KEY='a'\\''b$c'\n");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn file_save_writes_yaml_and_leaves_rc_files() {
        let home = temp_home("file");
        std::fs::write(home.join(".zshrc"), "export PATH=/tmp\n").unwrap();
        std::fs::write(home.join(".bashrc"), "export PATH=/tmp\n").unwrap();
        save(&home, "zsh", "file-key", Store::File).unwrap();
        assert_eq!(
            std::fs::read_to_string(home.join(".zshrc")).unwrap(),
            "export PATH=/tmp\n"
        );
        assert_eq!(
            std::fs::read_to_string(home.join(".bashrc")).unwrap(),
            "export PATH=/tmp\n"
        );
        let yaml = std::fs::read_to_string(conf_path(&home)).unwrap();
        let parsed: Conf = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed.destination.as_deref(), Some("file"));
        assert_eq!(parsed.api_key.as_deref(), Some("file-key"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(conf_path(&home))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _guard = ENV_LOCK.lock().expect("env lock");
        let _env = EnvGuard::set(None, None);
        let loaded = resolve_at(&home);
        assert!(
            loaded.api_key.as_deref() == Some("file-key"),
            "yaml key was not loaded"
        );
        assert_eq!(loaded.destination, Some(Store::File));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn environment_wins_and_keeps_the_saved_destination() {
        let home = temp_home("env");
        save(&home, "zsh", "from-file", Store::File).unwrap();
        let _guard = ENV_LOCK.lock().expect("env lock");
        let _env = EnvGuard::set(Some("from-env"), None);
        let loaded = resolve_at(&home);
        assert!(
            loaded.api_key.as_deref() == Some("from-env"),
            "environment key was not used"
        );
        assert_eq!(loaded.destination, Some(Store::File));
        assert_eq!(loaded.api_url, rnaapi::config::Settings::API_ADDRESS);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn file_update_stays_on_the_file() {
        let home = temp_home("update-file");
        save(&home, "bash", "one", Store::File).unwrap();
        save(&home, "bash", "two:three", Store::File).unwrap();
        let parsed: Conf = serde_yaml::from_str(
            &std::fs::read_to_string(conf_path(&home)).unwrap(),
        )
        .unwrap();
        assert_eq!(parsed.destination.as_deref(), Some("file"));
        assert_eq!(parsed.api_key.as_deref(), Some("two:three"));
        assert!(!home.join(".bashrc").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn bash_login_uses_bash_profile_when_it_exists() {
        let home = temp_home("bash");
        touch(&home.join(".bashrc"));
        touch(&home.join(".bash_profile"));
        touch(&home.join(".profile"));
        touch(&home.join(".zshrc"));
        let files = shell_rc_files(&home, "/bin/bash");
        assert_eq!(
            files,
            vec![
                home.join(".zshrc"),
                home.join(".bashrc"),
                home.join(".bash_profile"),
            ]
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn bash_without_bash_profile_uses_profile() {
        let home = temp_home("bash-profile");
        touch(&home.join(".profile"));
        let files = shell_rc_files(&home, "bash");
        assert_eq!(files, vec![home.join(".bashrc"), home.join(".profile")]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn zsh_includes_zprofile_only_when_the_file_exists() {
        let home = temp_home("zprofile");
        touch(&home.join(".zprofile"));
        let files = shell_rc_files(&home, "zsh");
        assert_eq!(files, vec![home.join(".zshrc"), home.join(".zprofile")]);
        assert!(!home.join(".profile").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn dash_uses_profile_not_a_made_up_bashrc() {
        let home = temp_home("dash");
        let files = shell_rc_files(&home, "/usr/bin/dash");
        assert_eq!(files, vec![home.join(".profile")]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn fish_assignment_is_updated_in_place() {
        let home = temp_home("fish");
        let config = home.join(".config/fish/config.fish");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "set -gx API_KEY 'old'\n").unwrap();
        save(&home, "fish", "next", Store::Shell).unwrap();
        assert_eq!(
            std::fs::read_to_string(&config).unwrap(),
            "set -gx API_KEY 'next'\n"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn keyring_record_keeps_the_secret_out_of_the_yaml() {
        let secret = "keyring-secret";
        let conf = conf_for(Store::Keyring, secret);
        assert!(conf.api_key.is_none());
        let encoded = encode_conf(&conf).unwrap();
        assert_eq!(encoded, "destination: keyring\n");
        assert!(!encoded.contains(secret));
        assert!(!encoded.contains("api_key"));
        let home = temp_home("keyring-yaml");
        write_conf(&home, &conf).unwrap();
        let yaml = std::fs::read_to_string(conf_path(&home)).unwrap();
        assert_eq!(yaml, "destination: keyring\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(conf_path(&home))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn keyring_load_does_not_use_a_plaintext_file_key() {
        let (key, error) = pick_saved_key(
            Some(Store::Keyring),
            Some("plaintext-file-key".into()),
            Err("The login keyring is locked. Unlock it and try again.".into()),
        );
        assert!(key.is_none(), "a locked keyring used another store");
        assert_eq!(
            error.as_deref(),
            Some("The login keyring is locked. Unlock it and try again.")
        );
        let (key, error) = pick_saved_key(
            Some(Store::Keyring),
            Some("plaintext-file-key".into()),
            Ok("from-keyring".into()),
        );
        assert!(
            key.as_deref() == Some("from-keyring"),
            "keyring secret was not used"
        );
        assert!(error.is_none());
        assert!(key.as_deref() != Some("plaintext-file-key"));
        let (file_key, file_error) = pick_saved_key(
            Some(Store::File),
            Some("plaintext-file-key".into()),
            Err("unused".into()),
        );
        assert!(file_key.as_deref() == Some("plaintext-file-key"));
        assert!(file_error.is_none());
        let (shell_key, shell_error) =
            pick_saved_key(Some(Store::Shell), None, Err("unused".into()));
        assert!(shell_key.is_none());
        assert!(shell_error.is_none());
    }

    #[test]
    fn environment_wins_over_a_keyring_destination() {
        let home = temp_home("env-keyring");
        write_conf(
            &home,
            &Conf {
                destination: Some("keyring".into()),
                api_key: Some("must-not-load".into()),
            },
        )
        .unwrap();
        let _guard = ENV_LOCK.lock().expect("env lock");
        let _env = EnvGuard::set(Some("from-env"), None);
        let loaded = resolve_at(&home);
        assert!(
            loaded.api_key.as_deref() == Some("from-env"),
            "environment key was not used"
        );
        assert_eq!(loaded.destination, Some(Store::Keyring));
        assert!(loaded.error.is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn keyring_failure_text_does_not_include_the_store_detail() {
        let missing = keyring_failure(keyring::Error::NoEntry);
        assert_eq!(missing, "No API key is stored in the login keyring.");
        let locked =
            keyring_failure(keyring::Error::NoStorageAccess(Box::new(
                std::io::Error::new(std::io::ErrorKind::Other, "object locked"),
            )));
        assert_eq!(
            locked,
            "The login keyring is locked. Unlock it and try again."
        );
        assert!(!locked.contains("object"));
        let other = keyring_failure(keyring::Error::PlatformFailure(Box::new(
            std::io::Error::new(std::io::ErrorKind::Other, "secret-value-xyz"),
        )));
        assert_eq!(other, "The login keyring is not available.");
        assert!(!other.contains("secret-value"));
    }

    #[test]
    fn tricky_keys_round_trip_through_yaml() {
        for key in [
            "plain", "true", "null", "a:b", "a#b", "a'b", "a\"b", "a\\b",
            "a b", "a$b",
        ] {
            let encoded = encode_conf(&Conf {
                destination: Some("file".into()),
                api_key: Some(key.to_string()),
            })
            .unwrap();
            let parsed: Conf = serde_yaml::from_str(&encoded).unwrap();
            assert_eq!(parsed.api_key.as_deref(), Some(key));
        }
    }

    #[test]
    fn launcher_mentions_the_same_variable_and_config_path() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging");
        let desktop =
            std::fs::read_to_string(root.join("rnadesk.desktop")).unwrap();
        let launch =
            std::fs::read_to_string(root.join("rnadesk-launch")).unwrap();
        assert!(desktop.contains("Exec=/usr/libexec/rnadesk-launch"));
        assert!(desktop.contains("Icon=rnadesk"));
        assert!(launch.contains(ENV_VAR));
        assert!(launch.contains(".config/rnadesk/conf.yaml"));
        assert!(launch.contains("exec /usr/bin/rnadesk"));
        let icon =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../pics/rnadesk.png");
        assert!(icon.is_file(), "rnadesk icon png is missing");
        let workflow = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../.github/workflows/release.yml"),
        )
        .unwrap();
        assert!(
            workflow
                .contains("/usr/share/icons/hicolor/512x512/apps/rnadesk.png")
        );
        assert!(!launch.contains("echo \"$API_KEY\""));
        assert!(!launch.contains("echo $API_KEY"));
        assert!(!launch.contains("printenv API_KEY"));
    }
}
