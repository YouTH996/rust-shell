use crate::{Command, Commands, Size, Ui, files};
use anyhow::{Context, Result};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::PathBuf,
};
use tokio::sync::mpsc;

impl From<Size> for PtySize {
    fn from(size: Size) -> Self {
        Self {
            cols: size.cols.max(2),
            rows: size.rows.max(1),
            ..Default::default()
        }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\"))
}

struct Shell(Box<dyn portable_pty::Child + Send + Sync>);
impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub async fn run(ui: Ui, size: Size, mut commands: Commands) -> Result<()> {
    let pair = native_pty_system().openpty(size.into())?;
    let exe = PathBuf::from(std::env::var_os("SystemRoot").context("找不到 Windows 目录")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut cmd = CommandBuilder::new(exe);
    cmd.arg("-NoProfile");
    cmd.cwd(home());
    let mut child = Shell(
        pair.slave
            .spawn_command(cmd)
            .context("PowerShell 启动失败")?,
    );
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let output = ui.clone();
    ui.emit("ready", "PowerShell");
    std::thread::spawn(move || {
        let mut buf = [0; 16384];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            output.output(&buf[..n]);
        }
    });
    let (tx, rx) = mpsc::unbounded_channel();
    let files = files::worker(ui, None, rx, None);
    tokio::pin!(files);
    let mut timer = tokio::time::interval(std::time::Duration::from_millis(300));
    loop {
        tokio::select! {
            _ = timer.tick() => if child.0.try_wait()?.is_some() {break},
            _ = &mut files => break,
            msg = commands.recv() => match msg {
                Some(Command::Input{data}) => {writer.write_all(data.as_bytes())?; writer.flush()?;}
                Some(Command::Resize{size}) => pair.master.resize(size.into())?,
                Some(Command::Files{request}) => {let _ = tx.send(request);}
                _ => break,
            }
        }
    }
    Ok(())
}
