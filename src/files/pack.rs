use super::{SftpSession, Ui, actions};
use crate::ssh::Handle;
use anyhow::{Context, Result, bail, ensure};
use russh::ChannelMsg;
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

fn quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn remote_tar(parent: &str, name: &str) -> Result<String> {
    actions::target(parent, name, true)?;
    Ok(format!(
        "command tar -czf - -C {} -- {}",
        quote(parent),
        quote(&format!("./{name}"))
    ))
}

fn remote_rm(parent: &str, name: &str, dir: bool) -> Result<String> {
    let path = actions::target(parent, name, true)?;
    let flag = if dir { " -r" } else { "" };
    Ok(format!("command rm{flag} -- {}", quote(&path)))
}

// Use a separate non-PTY channel so binary output is never decoded as terminal text.
async fn execute(
    ssh: &Handle,
    command: String,
    mut archive: Option<(&Ui, &str, &mut fs::File)>,
) -> Result<u64> {
    let mut channel = timeout(Duration::from_secs(20), ssh.channel_open_session()).await??;
    channel.exec(true, command).await?;
    channel.eof().await?;
    let mut status = None;
    let mut stderr = Vec::new();
    let mut size = 0u64;
    let mut last = Instant::now();
    while let Some(msg) = timeout(Duration::from_secs(180), channel.wait())
        .await
        .context("远端操作长时间无响应，请刷新并检查结果")?
    {
        match msg {
            ChannelMsg::Data { data } => {
                if let Some((ui, name, out)) = archive.as_mut() {
                    out.write_all(&data).await?;
                    size += data.len() as u64;
                    if last.elapsed().as_millis() > 180 {
                        ui.emit("progress", json!({"name":name,"done":size,"total":null}));
                        last = Instant::now();
                    }
                }
            }
            ChannelMsg::ExtendedData { data, .. } => {
                stderr.extend_from_slice(&data[..data.len().min(4096 - stderr.len())])
            }
            ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
            ChannelMsg::Failure => bail!("服务器拒绝执行请求"),
            ChannelMsg::Close => break,
            _ => {}
        }
    }
    let detail = String::from_utf8_lossy(&stderr);
    ensure!(
        status == Some(0),
        "远端操作失败（退出状态 {status:?}） {}",
        detail.trim()
    );
    Ok(size)
}

pub async fn remove(handle: &Handle, parent: &str, name: &str, dir: bool) -> Result<()> {
    execute(handle, remote_rm(parent, name, dir)?, None).await?;
    Ok(())
}

async fn local_tar(parent: &str, name: &str, file: fs::File) -> Result<()> {
    actions::target(parent, name, false)?;
    let tar = PathBuf::from(std::env::var_os("SystemRoot").context("未找到 Windows 目录")?)
        .join(r"System32\tar.exe");
    let result = tokio::process::Command::new(tar)
        .args(["-czf", "-", "-C", parent, "--", &format!("./{name}")])
        .stdin(Stdio::null())
        .stdout(Stdio::from(file.into_std().await))
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .creation_flags(0x08000000)
        .spawn()
        .context("无法启动系统 tar.exe")?
        .wait_with_output()
        .await?;
    ensure!(
        result.status.success(),
        "打包失败 {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}

pub(crate) async fn create(
    ui: &Ui,
    handle: Option<&Handle>,
    parent: &str,
    name: &str,
    dest: &Path,
) -> Result<u64> {
    let title = dest.file_name().context("无效文件名")?.to_string_lossy();
    if handle.is_none() {
        let source = fs::canonicalize(actions::target(parent, name, false)?).await?;
        let base = fs::canonicalize(dest.parent().context("请选择保存位置")?).await?;
        ensure!(!base.starts_with(&source), "压缩包不能放在正在打包的目录中");
    }
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(dest)
        .await
        .context("无法创建压缩包，请选择未使用的名称")?;
    ui.emit("progress", json!({"name":title,"done":0,"total":null}));
    let result: Result<u64> = async {
        if let Some(handle) = handle {
            execute(
                handle,
                remote_tar(parent, name)?,
                Some((ui, &title, &mut output)),
            )
            .await?;
            output.flush().await?;
            drop(output);
        } else {
            local_tar(parent, name, output).await?;
        }
        let mut check = fs::File::open(dest).await?;
        let mut header = [0u8; 2];
        check.read_exact(&mut header).await?;
        ensure!(
            header == [0x1f, 0x8b],
            "打包输出不是 gzip 格式，请检查远端 tar 或登录脚本输出"
        );
        Ok(check.metadata().await?.len())
    }
    .await;
    match result {
        Ok(size) => {
            ui.emit("complete", json!({"name":title,"total":size}));
            Ok(size)
        }
        Err(e) => {
            let _ = fs::remove_file(dest).await;
            Err(e)
        }
    }
}

pub async fn save(
    ui: &Ui,
    sftp: Option<&SftpSession>,
    handle: Option<&Handle>,
    parent: &str,
    name: &str,
) -> Result<()> {
    ensure!(sftp.is_some() == handle.is_some(), "此会话无法使用打包传输");
    actions::target(parent, name, sftp.is_some())?;
    let suggested = if actions::windows_name(name).is_ok() {
        format!("{name}.tar.gz")
    } else {
        "archive.tar.gz".to_string()
    };
    let path = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("打包传输 · 保存为 tar.gz")
            .set_file_name(suggested)
            .save_file()
    })
    .await?;
    if let Some(dest) = path {
        create(ui, handle, parent, name, &dest).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quote_one_path_and_reject_unsafe_targets() {
        assert_eq!(
            remote_rm("/srv", "-a b's", true).unwrap(),
            r"command rm -r -- '/srv/-a b'\''s'"
        );
        assert_eq!(
            remote_tar("/home/test", "a & b").unwrap(),
            "command tar -czf - -C '/home/test' -- './a & b'"
        );
        for bad in ["", ".", "..", "/", "x/../y", "a\nb"] {
            assert!(remote_rm("/", bad, true).is_err())
        }
        assert!(remote_rm("/srv/../", "x", true).is_err());
    }
}
