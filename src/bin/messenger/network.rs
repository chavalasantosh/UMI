//! Persistent private loopback network. A gateway reload rotates its local tokens.
use super::*;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
pub const DOMAINS: [&str; 3] = ["orbit", "harbor", "meadow"];
struct Service(Child);
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn start(cmd: &mut Command) -> Result<(Service, u16)> {
    let mut child = Service(cmd.stdout(Stdio::piped()).spawn().map_err(|_| INTERNAL)?);
    let stdout = child.0.stdout.take().ok_or(INTERNAL)?;
    let line = BufReader::new(stdout)
        .lines()
        .next()
        .ok_or(INTERNAL)?
        .map_err(|_| INTERNAL)?;
    let port = line
        .parse::<std::net::SocketAddr>()
        .map_err(|_| INTERNAL)?
        .port();
    Ok((child, port))
}
fn command(binary: &str, dir: &Path) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap().with_file_name(format!(
        "{}{}",
        binary,
        std::env::consts::EXE_SUFFIX
    )));
    cmd.current_dir(dir).env_clear().stdin(Stdio::null());
    for k in [
        "PATH",
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "USERPROFILE",
        "HOME",
        "LD_LIBRARY_PATH",
        "DYLD_LIBRARY_PATH",
    ] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    cmd.env("UMI_AUDIENCE", "messenger")
        .env("UMI_STORAGE", "sqlite");
    cmd
}
fn admin(dir: &Path, args: &[&str]) -> Result<String> {
    let o = command("switch", dir)
        .args(args)
        .output()
        .map_err(|_| INTERNAL)?;
    if !o.status.success() {
        return Err(INTERNAL);
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().into())
}
pub fn node() -> Result<Option<String>> {
    match std::env::var("UMI_NODE") {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Ok(s) if DOMAINS.contains(&s.as_str()) => Ok(Some(s)),
        _ => Err(BAD),
    }
}
pub fn enroll(root: &Path, domain: &str) -> Result<String> {
    let dir = root.join(domain);
    let op = if dir.join("private.pk8").exists() {
        "public"
    } else {
        "keygen"
    };
    admin(&dir, &[op, "private.pk8"])
}
pub fn folder() -> Result<PathBuf> {
    let home = if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    };
    let scoped = node()?;
    if scoped.is_some() && std::env::var_os("UMI_MESSENGER_DIR").is_none() {
        return Err(BAD);
    }
    let path = std::env::var_os("UMI_MESSENGER_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os(home).map(|s| PathBuf::from(s).join(".umi-messenger")))
        .filter(|s| s.is_absolute())
        .ok_or(INTERNAL)?;
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(&path).map_err(|_| INTERNAL)?;
    let marker = path.join("node.txt");
    let id = scoped.as_deref().unwrap_or("combined");
    if marker.exists() {
        if std::fs::read_to_string(&marker).map_err(|_| INTERNAL)? != id {
            return Err(CONFLICT);
        }
    } else {
        if scoped.is_some()
            && (path.join("messenger.sqlite").exists() || path.join("switch").exists())
        {
            return Err(CONFLICT);
        }
        std::fs::write(&marker, id).map_err(|_| INTERNAL)?;
    }
    for name in DOMAINS
        .into_iter()
        .chain(["switch"])
        .filter(|d| scoped.as_deref().is_none_or(|s| s == *d))
    {
        b.create(path.join(name)).map_err(|_| INTERNAL)?;
    }
    Ok(path)
}
pub struct Network {
    root: PathBuf,
    port: u16,
    gateways: HashMap<String, Service>,
    clients: HashMap<String, Gateway>,
    _switch: Option<Service>,
    pub domain: Option<String>,
    _lock: Connection,
}
impl Network {
    pub fn start(root: PathBuf, db: &Connection) -> Result<Self> {
        let lock = Connection::open(root.join("run.sqlite"))?;
        lock.busy_timeout(std::time::Duration::ZERO)?;
        lock.execute_batch("BEGIN EXCLUSIVE")
            .map_err(|_| CONFLICT)?;
        if let Some(domain) = node()? {
            let port = std::env::var("UMI_NETWORK_PORT")
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|p| *p != 0)
                .ok_or(BAD)?;
            if !root.join(&domain).join("private.pk8").exists() {
                return Err(BAD);
            }
            let mut net = Self {
                root,
                port,
                gateways: HashMap::new(),
                clients: HashMap::new(),
                _switch: None,
                domain: Some(domain.clone()),
                _lock: lock,
            };
            net.reload(db, &domain)?;
            return Ok(net);
        }
        let sw = root.join("switch");
        for provider in DOMAINS {
            let dir = root.join(provider);
            if !dir.join("enrolled").exists() {
                let op = if dir.join("private.pk8").exists() {
                    "public"
                } else {
                    "keygen"
                };
                let public = admin(&dir, &[op, "private.pk8"])?;
                admin(&sw, &["approve", provider, &public])?;
                std::fs::write(dir.join("enrolled"), public).map_err(|_| INTERNAL)?;
            } else if !sw.join("signed.sqlite").exists() || !dir.join("private.pk8").exists() {
                return Err(INTERNAL);
            }
        }
        let (child, port) = start(
            command("switch", &sw)
                .arg("serve")
                .env("UMI_NETWORK_PORT", "0"),
        )?;
        let mut net = Self {
            root,
            port,
            gateways: HashMap::new(),
            clients: HashMap::new(),
            _switch: Some(child),
            domain: None,
            _lock: lock,
        };
        for domain in DOMAINS {
            net.reload(db, domain)?;
        }
        Ok(net)
    }
    pub fn reload(&mut self, db: &Connection, domain: &str) -> Result<()> {
        if self.domain.as_deref().is_some_and(|d| d != domain) || !DOMAINS.contains(&domain) {
            return Err(BAD);
        }
        let mut stmt = db.prepare("SELECT address FROM people WHERE domain=?")?;
        let addresses = stmt
            .query_map([domain], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if addresses.is_empty() {
            return Ok(());
        }
        let locals: Vec<_> = addresses
            .iter()
            .map(|a| {
                a.split_once('@')
                    .map(|(local, _)| (local, uuid()))
                    .ok_or(INTERNAL)
            })
            .collect::<Result<Vec<_>>>()?;
        let exe = if domain == "harbor" {
            "harbor"
        } else {
            "provider"
        };
        let (child, port) = start(
            command(exe, &self.root.join(domain))
                .env("UMI_NETWORK_PORT", self.port.to_string())
                .env("UMI_PROVIDER_PORT", "0")
                .env("UMI_PROVIDER", domain)
                .env("UMI_SIGNING_FILE", "private.pk8")
                .env("UMI_ACCOUNTS", json!(locals).to_string()),
        )?;
        for (addr, (_, token)) in addresses.iter().zip(locals) {
            self.clients
                .insert(addr.clone(), Gateway::local(port, token)?);
        }
        self.gateways.insert(domain.into(), child);
        Ok(())
    }
    pub fn client(&self, addr: &str) -> Result<Gateway> {
        self.clients.get(addr).cloned().ok_or(INTERNAL)
    }
}
