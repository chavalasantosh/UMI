//! Local process supervisor. The manually enrolled mode needs no supervisor.
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const NODES: [&str; 3] = ["orbit", "harbor", "meadow"];
fn cmd(root: &Path, name: &str) -> Result<Command> {
    let mut c = Command::new(
        env::current_exe()?.with_file_name(format!("{name}{}", env::consts::EXE_SUFFIX)),
    );
    c.current_dir(root)
        .env("UMI_STORAGE", "sqlite")
        .env("UMI_AUDIENCE", "messenger");
    Ok(c)
}
fn node(root: &Path, name: &str) -> Result<Command> {
    let mut c = cmd(root, "messenger")?;
    c.env("UMI_NODE", name)
        .env("UMI_MESSENGER_DIR", root.join(name));
    Ok(c)
}
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut input) = self.0.stdin.take() {
            let _ = writeln!(input);
        } else {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}
fn launch(c: &mut Command, server: bool) -> Result<(Running, String)> {
    let mut child = Running(
        c.stdout(Stdio::piped())
            .stdin(if server {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .spawn()?,
    );
    let mut reader = BufReader::new(child.0.stdout.take().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first)? == 0 {
        return Err("Service failed to start".into());
    }
    std::thread::spawn(move || {
        let _ = io::copy(&mut reader, &mut io::sink());
    });
    Ok((child, first.trim().to_owned()))
}
fn main() -> Result<()> {
    let root = env::var_os("UMI_FEDERATION_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os(if cfg!(windows) {
                "LOCALAPPDATA"
            } else {
                "HOME"
            })
            .map(|v| PathBuf::from(v).join(".umi-federation"))
        })
        .filter(|p| p.is_absolute())
        .ok_or("Set an absolute UMI_FEDERATION_DIR")?;
    let mut dirs = fs::DirBuilder::new();
    dirs.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dirs.mode(0o700);
    }
    let sw = root.join("relay");
    dirs.create(&sw)?;
    let lock = rusqlite::Connection::open(root.join("supervisor.sqlite"))?;
    lock.busy_timeout(std::time::Duration::ZERO)?;
    lock.execute_batch("BEGIN EXCLUSIVE")?;
    for domain in NODES {
        let marker = sw.join(format!("{domain}.pub"));
        if marker.exists()
            && (!sw.join("signed.sqlite").exists()
                || !root.join(domain).join(domain).join("private.pk8").exists())
        {
            return Err("Incomplete installation. Restore all provider and relay folders.".into());
        }
        let key = node(&root, domain)?.arg("enroll").output()?;
        if !key.status.success() {
            return Err("Cannot enroll node".into());
        }
        let public = String::from_utf8(key.stdout)?.trim().to_owned();
        if marker.exists() {
            if fs::read_to_string(marker)? != public {
                return Err("Provider key mismatch".into());
            }
        } else {
            if !cmd(&sw, "switch")?
                .args(["approve", domain, &public])
                .status()?
                .success()
            {
                return Err("Approval failed".into());
            }
            fs::write(marker, public)?;
        }
    }
    let (_switch, addr) = launch(
        cmd(&sw, "switch")?
            .env("UMI_NETWORK_PORT", "0")
            .arg("serve"),
        true,
    )?;
    let port = addr.parse::<std::net::SocketAddr>()?.port();
    let start = |name: &str| -> Result<Running> {
        let (service, url) = launch(
            node(&root, name)?.env("UMI_NETWORK_PORT", port.to_string()),
            false,
        )?;
        if !url.starts_with("http://127.0.0.1:") {
            return Err("Unexpected provider output".into());
        }
        println!("{name} {url}");
        Ok(service)
    };
    println!("UMI | Separate providers. Keep the following launch links private.");
    let mut apps = BTreeMap::new();
    for name in NODES {
        apps.insert(name.to_string(), start(name)?);
    }
    println!(
        "Commands: status, stop harbor, start harbor, restart orbit, quit. Use test messages only."
    );
    for line in io::stdin().lock().lines() {
        let line = line?;
        match line.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["quit"] | [] => break,
            ["status"] => {
                for name in NODES {
                    let up = match apps.get_mut(name) {
                        Some(proc) => proc.0.try_wait()?.is_none(),
                        None => false,
                    };
                    println!("{} {}", name, if up { "running" } else { "offline" });
                }
            }
            [op, name] if NODES.contains(name) && matches!(*op, "stop" | "start" | "restart") => {
                if *op != "start" {
                    drop(apps.remove(*name));
                    println!("{name} stopped");
                }
                if *op != "stop" && !apps.contains_key(*name) {
                    apps.insert(name.to_string(), start(name)?);
                }
            }
            _ => println!("Use status, stop NAME, start NAME, restart NAME or quit."),
        }
    }
    Ok(())
}
