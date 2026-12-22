use crate::{Command, Commands, Size, Ui, data_dir, files, monitor};
use anyhow::{Context, Result, bail, ensure};
use russh::{
    ChannelMsg, client,
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, load_secret_key},
};
use russh_sftp::client::SftpSession;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::{sleep, timeout},
};
use zeroize::Zeroizing;

#[derive(Deserialize)]
pub struct Target {
    #[serde(flatten)]
    account: crate::credentials::Account,
    key: String,
    password: String,
    monitor: bool,
}

pub(crate) struct Client {
    endpoint: String,
    ui: Ui,
    approval: Option<oneshot::Receiver<bool>>,
}

// Re-read under the lock after an approval so concurrent tabs cannot replace a pin.
fn check_pin(path: &Path, endpoint: &str, fingerprint: &str, approved: bool) -> Result<bool> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _lock = LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("无法读取信任记录"))?;
    let mut pins: BTreeMap<String, String> = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("主机指纹记录损坏")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e.into()),
    };
    if let Some(pin) = pins.get(endpoint) {
        ensure!(
            pin == fingerprint,
            "主机指纹已变更，已阻止连接。请向管理员核实 {endpoint} 的指纹。"
        );
        return Ok(true);
    }
    if !approved {
        return Ok(false);
    }
    pins.insert(endpoint.to_string(), fingerprint.to_string());
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec_pretty(&pins)?)?;
    fs::rename(tmp, path)?;
    Ok(true)
}

impl client::Handler for Client {
    type Error = anyhow::Error;
    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        let public = key.public_key();
        let fingerprint = public.fingerprint(HashAlg::Sha256).to_string();
        let store = data_dir().join("known_hosts.json");
        if check_pin(&store, &self.endpoint, &fingerprint, false)? {
            return Ok(true);
        }
        let approval = self.approval.take().context("未知主机密钥")?;
        self.ui.emit("verify",json!({"host":self.endpoint,"algorithm":public.algorithm().to_string(),"fingerprint":fingerprint}));
        ensure!(approval.await.unwrap_or(false), "已取消主机验证");
        check_pin(&store, &self.endpoint, &fingerprint, true)
    }
}

pub(crate) type Handle = client::Handle<Client>;

pub(crate) async fn login(
    ui: &Ui,
    target: Target,
    verify: oneshot::Receiver<bool>,
) -> Result<Handle> {
    let Target {
        account,
        key,
        password,
        ..
    } = target;
    let mut password = Zeroizing::new(password);
    let slot = if key.is_empty() {
        account.slot()?
    } else {
        None
    };
    let crate::credentials::Account {
        host, port, user, ..
    } = account;
    ensure!(
        !host.is_empty() && !user.is_empty() && port > 0,
        "请填写主机、端口和用户名"
    );
    let handler = Client {
        endpoint: format!("[{}]:{port}", host.to_ascii_lowercase()),
        ui: ui.clone(),
        approval: Some(verify),
    };
    let config = client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        ..Default::default()
    };
    let socket = timeout(
        Duration::from_secs(12),
        TcpStream::connect((host.as_str(), port)),
    )
    .await
    .context("连接超时")??;
    socket.set_nodelay(true)?;
    let mut handle = timeout(
        Duration::from_secs(120),
        client::connect_stream(Arc::new(config), socket, handler),
    )
    .await
    .context("握手或主机验证超时")??;
    // Never obtain a stored password until SSH has verified the server key.
    let supplied = !password.is_empty();
    if let Some(slot) = &slot
        && !supplied
    {
        match slot.read()? {
            Some(saved) => password = saved,
            None => {
                ui.emit("passwordMissing", true);
                bail!("找不到已保存的密码，请重新输入")
            }
        }
    }
    let auth = timeout(Duration::from_secs(30), async {
        if key.is_empty() {
            Ok::<_, anyhow::Error>(
                handle
                    .authenticate_password(user.as_str(), password.as_str())
                    .await?,
            )
        } else {
            let pass = (!password.is_empty()).then_some(password.as_str());
            let secret = load_secret_key(key, pass).context("无法读取私钥，请检查格式和口令")?;
            let alg = handle.best_supported_rsa_hash().await?.flatten();
            Ok(handle
                .authenticate_publickey(
                    user.as_str(),
                    PrivateKeyWithHashAlg::new(Arc::new(secret), alg),
                )
                .await?)
        }
    })
    .await
    .context("认证超时")??;
    ensure!(auth.success(), "认证失败，请检查用户名和凭据");
    if let Some(slot) = slot
        && supplied
    {
        match slot.write(&user, &password) {
            Ok(()) => ui.emit("passwordSaved", true),
            Err(err) => ui.emit("passwordError", format!("已连接，但密码未能保存 · {err:#}")),
        }
    }
    Ok(handle)
}

async fn sample(handle: &Handle) -> Result<Vec<u8>> {
    let mut channel = handle.channel_open_session().await?;
    channel.exec(true, monitor::LINUX_SAMPLE).await?;
    let mut output = Vec::new();
    while let Some(event) = channel.wait().await {
        match event {
            ChannelMsg::Data { data } => {
                ensure!(output.len() + data.len() <= 65536, "监控响应太大");
                output.extend_from_slice(&data);
            }
            ChannelMsg::Failure => bail!("远端不允许执行监控命令"),
            ChannelMsg::Eof | ChannelMsg::Close => break,
            _ => {}
        }
    }
    Ok(output)
}

async fn watch(ui: &Ui, handle: &Handle) -> Result<()> {
    let mut counter = monitor::Counter::default();
    loop {
        let data = timeout(Duration::from_secs(10), sample(handle))
            .await
            .context("监控超时")??;
        counter.report(ui, &data)?;
        sleep(Duration::from_secs(3)).await;
    }
}

async fn file_service(
    ui: &Ui,
    handle: &Handle,
    rx: mpsc::UnboundedReceiver<files::Request>,
) -> Result<()> {
    let sftp = timeout(Duration::from_secs(15), async {
        let channel = handle.channel_open_session().await?;
        channel.request_subsystem(true, "sftp").await?;
        Ok::<_, anyhow::Error>(SftpSession::new(channel.into_stream()).await?)
    })
    .await
    .context("SFTP 启动超时")??;
    files::worker(ui.clone(), Some(sftp), rx, Some(handle)).await;
    Ok(())
}

pub async fn run(
    ui: Ui,
    target: Target,
    size: Size,
    mut commands: Commands,
    verify: oneshot::Receiver<bool>,
) -> Result<()> {
    let mut monitoring = target.monitor;
    let handle = login(&ui, target, verify).await?;
    let mut channel = handle.channel_open_session().await?;
    channel
        .request_pty(
            true,
            "xterm-256color",
            size.cols.into(),
            size.rows.into(),
            0,
            0,
            &[],
        )
        .await?;
    channel.request_shell(true).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let mut sftp = true;
    let files = file_service(&ui, &handle, rx);
    let stats = watch(&ui, &handle);
    tokio::pin!(files, stats);
    let mut confirmations = 0;
    loop {
        tokio::select! {
            event=channel.wait()=>match event{
                Some(ChannelMsg::Data{data}|ChannelMsg::ExtendedData{data,..})=>ui.output(&data),
                Some(ChannelMsg::Success)=>{
                    confirmations+=1;
                    if confirmations==2 {ui.emit("ready","SSH")}
                }
                Some(ChannelMsg::Failure)=>bail!("服务器拒绝了终端请求"),
                Some(ChannelMsg::Close|ChannelMsg::Eof)|None=>break,
                _=>{}
            },
            result=&mut stats, if monitoring=>{
                monitoring=false;
                if let Err(e)=result {ui.emit("monitorError",format!("{e:#}"))}
            }
            result=&mut files, if sftp=>{
                sftp=false;
                if let Err(e)=result {ui.emit("fileError",format!("SFTP 不可用 · {e:#}"))}
            }
            msg=commands.recv()=>match msg {
                Some(Command::Input{data})=>channel.data_bytes(data).await?,
                Some(Command::Resize{size})=>channel.window_change(size.cols.into(),size.rows.into(),0,0).await?,
                Some(Command::Files{request})=>if tx.send(request).is_err() {ui.emit("fileError","此主机无法使用 SFTP")},
                _=>break,
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin_requires_approval_and_rejects_changes() {
        let path = std::env::temp_dir().join(format!("rustshell-test-{}.json", std::process::id()));
        let host = "[test]:22";
        assert!(!check_pin(&path, host, "one", false).unwrap());
        assert!(check_pin(&path, host, "one", true).unwrap());
        assert!(check_pin(&path, host, "one", false).unwrap());
        assert!(check_pin(&path, host, "two", true).is_err());
        assert!(!check_pin(&path, "[test]:2222", "one", false).unwrap());
        fs::remove_file(path).unwrap();
    }
}
