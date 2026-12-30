use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use umi::sdk::Gateway;
use uuid::Uuid;
pub const A: &str = "a@orbit";
pub const B: &str = "b@harbor";
pub struct Lab {
    dir: PathBuf,
    children: Vec<Child>,
    switch: PathBuf,
    port: u16,
    router: Option<Child>,
    harbor_exe: PathBuf,
    running: Option<(Child, Gateway)>,
}
impl Drop for Lab {
    fn drop(&mut self) {
        self.stop_harbor();
        self.stop_switch();
        for child in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
impl Lab {
    fn command(&self, exe: &Path) -> Command {
        let mut c = Command::new(exe);
        c.env_clear();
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
                c.env(k, v);
            }
        }
        c.current_dir(self.dir.join("switch"))
            .env_remove("UMI_SWITCH_PORTS")
            .env_remove("UMI_MEMBER_KEY")
            .env_remove("UMI_OUTBOX")
            .env("UMI_STORAGE", "sqlite")
            .env("UMI_AUDIENCE", "lab")
            .stdin(Stdio::null());
        c
    }
    pub fn admin(&self, args: &[&str]) -> String {
        let r = self
            .command(&self.switch)
            .args(args)
            .output()
            .expect("switch command");
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        String::from_utf8(r.stdout).unwrap().trim().into()
    }
    fn start(&mut self, c: &mut Command) -> u16 {
        self.children.push(
            c.stdout(Stdio::piped())
                .spawn()
                .expect("Build switch and provider first"),
        );
        let out = self.children.last_mut().unwrap().stdout.take().unwrap();
        let line = BufReader::new(out)
            .lines()
            .next()
            .expect("service failed to start")
            .unwrap();
        line.parse::<std::net::SocketAddr>().unwrap().port()
    }
    pub fn stop_switch(&mut self) {
        if let Some(mut child) = self.router.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    pub fn switch_online(&mut self) -> bool {
        self.router
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }
    pub fn start_switch(&mut self) -> std::io::Result<()> {
        if self.switch_online() {
            return Ok(());
        }
        self.stop_switch();
        let mut child = self
            .command(&self.switch)
            .env("UMI_NETWORK_PORT", self.port.to_string())
            .arg("serve")
            .stdout(Stdio::piped())
            .spawn()?;
        let port = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next()
            .and_then(Result::ok)
            .and_then(|s| s.parse::<std::net::SocketAddr>().ok())
            .map(|a| a.port());
        self.router = Some(child);
        if let Some(port) = port {
            self.port = port;
            Ok(())
        } else {
            self.stop_switch();
            Err(std::io::Error::other("Switch failed to start"))
        }
    }
    pub fn stop_harbor(&mut self) {
        if let Some((mut child, _)) = self.running.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    pub fn active(&mut self) -> Option<Gateway> {
        let (child, gateway) = self.running.as_mut()?;
        if matches!(child.try_wait(), Ok(None)) {
            Some(gateway.clone())
        } else {
            None
        }
    }
    pub fn start_harbor(&mut self) -> (Gateway, Gateway) {
        self.stop_harbor();
        let tokens = [Uuid::new_v4().to_string(), Uuid::new_v4().to_string()];
        let port = self.start(
            self.command(&self.harbor_exe)
                .current_dir(self.dir.join("harbor"))
                .env("UMI_NETWORK_PORT", self.port.to_string())
                .env("UMI_PROVIDER_PORT", "0")
                .env("UMI_SIGNING_FILE", "signing.pk8")
                .env("UMI_PROVIDER", "harbor")
                .env(
                    "UMI_ACCOUNTS",
                    json!([["b", tokens[0]], ["c", tokens[1]]]).to_string(),
                ),
        );
        let [b, c] = tokens.map(|t| Gateway::local(port, t).unwrap());
        self.running = Some((self.children.pop().unwrap(), b.clone()));
        (b, c)
    }
    pub fn launch(switch: &Path, provider: &Path, harbor: &Path) -> (Self, Gateway) {
        let dir = std::env::temp_dir().join(format!("umi-{}", Uuid::new_v4()));
        #[allow(unused_mut)]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).unwrap();
        let mut lab = Self {
            dir,
            children: vec![],
            switch: switch.into(),
            port: 0,
            router: None,
            harbor_exe: harbor.into(),
            running: None,
        };
        builder.create(lab.dir.join("switch")).unwrap();
        for name in ["orbit", "harbor"] {
            let provider_dir = lab.dir.join(name);
            builder.create(&provider_dir).unwrap();
            let out = lab
                .command(switch)
                .current_dir(provider_dir)
                .args(["keygen", "signing.pk8"])
                .output()
                .unwrap();
            assert!(out.status.success());
            let public = String::from_utf8(out.stdout).unwrap();
            let public = public.trim();
            lab.admin(&["approve", name, public]);
        }
        lab.start_switch().unwrap();
        let token = Uuid::new_v4().to_string();
        let port = lab.start(
            lab.command(provider)
                .current_dir(lab.dir.join("orbit"))
                .env("UMI_NETWORK_PORT", lab.port.to_string())
                .env("UMI_PROVIDER_PORT", "0")
                .env("UMI_SIGNING_FILE", "signing.pk8")
                .env("UMI_PROVIDER", "orbit")
                .env("UMI_ACCOUNTS", json!([["a", token]]).to_string()),
        );
        (lab, Gateway::local(port, token).unwrap())
    }
}
