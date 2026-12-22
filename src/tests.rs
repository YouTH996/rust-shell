use super::*;
use russh::{
    Channel, ChannelId, Pty,
    keys::{Algorithm, PrivateKey},
    server::{self, Auth, ChannelOpenHandle, Msg, Session as ServerSession},
};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, Status, StatusCode,
};
use serde_json::Value;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, time::timeout};
const SIZE: Size = Size {
    cols: 100,
    rows: 32,
};

fn capture() -> (Ui, mpsc::UnboundedReceiver<Value>) {
    capture_with_decision(|_| (files::upload::Choice::Skip, false))
}
fn capture_with_decision(
    decide: impl Fn(&Value) -> (files::upload::Choice, bool) + Send + Sync + 'static,
) -> (Ui, mpsc::UnboundedReceiver<Value>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let prompts = files::upload::Prompts::default();
    (
        Ui {
            id: 1,
            uploads: prompts.clone(),
            sender: Arc::new(move |event| {
                if event["kind"] == "uploadConflict" {
                    let value = &event["value"];
                    let (choice, all) = decide(value);
                    prompts.answer(value["token"].as_u64().unwrap(), choice, all);
                }
                let _ = tx.send(event);
            }),
        },
        rx,
    )
}

#[tokio::test]
async fn conpty_shell_io() -> Result<()> {
    let (ui, mut events) = capture();
    let (tx, rx) = mpsc::unbounded_channel();
    let shell = tokio::spawn(local::run(ui, SIZE, rx));
    let mut buf = Vec::new();
    let mut sent = false;
    timeout(Duration::from_secs(12), async {
        while let Some(event) = events.recv().await {
            if event["kind"] == "data" {
                let chunk = STANDARD.decode(event["value"].as_str().unwrap())?;
                // ConPTY asks the terminal emulator for its initial cursor position.
                if chunk.windows(4).any(|v| v == b"\x1b[6n") {
                    tx.send(Command::Input {
                        data: "\x1b[1;1R".into(),
                    })?;
                }
                buf.extend(chunk);
            }
            if !sent && String::from_utf8_lossy(&buf).contains("PS ") {
                sent = true;
                tx.send(Command::Resize {
                    size: Size { cols: 80, rows: 25 },
                })?;
                tx.send(Command::Input {
                    data: "Write-Output (2026 * 1234)\r".into(),
                })?;
            }
            if String::from_utf8_lossy(&buf).contains("2500084") {
                break;
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await
    .unwrap_or_else(|_| panic!("PTY output: {:?}", String::from_utf8_lossy(&buf)))?;
    drop(tx);
    shell.await??;
    assert!(String::from_utf8_lossy(&buf).contains("2500084"));
    Ok(())
}

#[derive(Default)]
struct Fixture(HashMap<ChannelId, Channel<Msg>>);
impl server::Handler for Fixture {
    type Error = anyhow::Error;
    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth> {
        if password == "invalid-test" {
            return Ok(Auth::reject());
        }
        assert_eq!((user, password), ("test", "fixture"));
        Ok(Auth::Accept)
    }
    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth> {
        assert_eq!(user, "test");
        assert_eq!(key.public_key.algorithm(), Algorithm::Ed25519);
        Ok(Auth::Accept)
    }
    async fn channel_open_session(
        &mut self,
        ch: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut ServerSession,
    ) -> Result<()> {
        self.0.insert(ch.id(), ch);
        reply.accept().await;
        Ok(())
    }
    async fn pty_request(
        &mut self,
        id: ChannelId,
        _: &str,
        cols: u32,
        rows: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        s: &mut ServerSession,
    ) -> Result<()> {
        assert_eq!((cols, rows), (100, 32));
        s.channel_success(id)?;
        Ok(())
    }
    async fn shell_request(&mut self, id: ChannelId, s: &mut ServerSession) -> Result<()> {
        s.channel_success(id)?;
        Ok(())
    }
    async fn data(&mut self, id: ChannelId, data: &[u8], s: &mut ServerSession) -> Result<()> {
        if self.0.contains_key(&id) {
            s.data(id, data.to_vec())?;
        }
        Ok(())
    }
    async fn exec_request(
        &mut self,
        id: ChannelId,
        cmd: &[u8],
        s: &mut ServerSession,
    ) -> Result<()> {
        s.channel_success(id)?;
        // Respond with fixtures only. No shell commands execute on the test host.
        let status = match std::str::from_utf8(cmd)? {
            "command rm -r -- '/home/test/目录'" => 0,
            "command rm -- '/home/test/拒绝'" => 1,
            "command tar -czf - -C '/home/test' -- './目录'" => {
                s.data(id, std::fs::read(data_dir().join("fixture.tar.gz"))?)?;
                0
            }
            command => {
                assert_eq!(command, monitor::LINUX_SAMPLE);
                s.data(id, b"H fixture\nC 1024 128\nM 512 128 0 0\n".to_vec())?;
                0
            }
        };
        s.exit_status_request(id, status)?;
        s.eof(id)?;
        s.close(id)?;
        Ok(())
    }
    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        s: &mut ServerSession,
    ) -> Result<()> {
        assert_eq!(name, "sftp");
        let ch = self.0.remove(&id).unwrap();
        s.channel_success(id)?;
        russh_sftp::server::run(ch.into_stream(), Directory::default()).await;
        Ok(())
    }
}
struct Directory {
    listed: bool,
    reject_write: bool,
    reject_replace: bool,
    modes: HashMap<String, u32>,
    files: HashMap<String, Vec<u8>>,
    dirs: std::collections::HashSet<String>,
    links: std::collections::HashSet<String>,
}
impl Default for Directory {
    fn default() -> Self {
        Self {
            listed: false,
            reject_write: false,
            reject_replace: false,
            modes: HashMap::new(),
            files: HashMap::from([("/home/test/已存在.txt".into(), b"original".to_vec())]),
            dirs: ["/", "/home", "/home/test"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            links: Default::default(),
        }
    }
}
impl Directory {
    fn exists(&self, path: &str) -> bool {
        self.dirs.contains(path) || self.files.contains_key(path) || self.links.contains(path)
    }
    fn check_parent(&self, path: &str) -> Result<(), StatusCode> {
        let (parent, _) = path.rsplit_once('/').unwrap();
        if parent.is_empty() || self.dirs.contains(parent) {
            Ok(())
        } else {
            Err(StatusCode::NoSuchFile)
        }
    }
}
impl russh_sftp::server::Handler for Directory {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        Ok(Name {
            id,
            files: vec![File::dummy(if path == "." { "/home/test" } else { &path })],
        })
    }
    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, StatusCode> {
        self.listed = false;
        Ok(Handle {
            id,
            handle: path.into(),
        })
    }
    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        if self.listed {
            return Err(StatusCode::Eof);
        }
        self.listed = true;
        let dir = std::str::from_utf8(handle.as_bytes()).unwrap();
        let paths = self
            .files
            .keys()
            .chain(&self.dirs)
            .chain(&self.links)
            .filter(|p| p.rsplit_once('/').is_some_and(|(parent, _)| parent == dir))
            .cloned()
            .collect::<Vec<_>>();
        let mut files = Vec::new();
        for path in paths {
            let mut item = File::dummy(path.rsplit('/').next().unwrap());
            item.attrs = self.lstat(id, path).await?.attrs;
            files.push(item);
        }
        if files.is_empty() {
            return Err(StatusCode::Eof);
        }
        Ok(Name { id, files })
    }
    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        if !self.exists(&path) {
            return Err(StatusCode::NoSuchFile);
        }
        self.modes.insert(path.clone(), attrs.permissions.unwrap());
        self.close(id, path.into()).await
    }
    async fn rename(&mut self, id: u32, from: String, to: String) -> Result<Status, StatusCode> {
        if self.reject_replace && from.contains("/.rustshell-") && !from.ends_with(".bak") {
            return Err(StatusCode::PermissionDenied);
        }
        if self.exists(&to) {
            return Err(StatusCode::Failure);
        }
        let contents = self.files.remove(&from).ok_or(StatusCode::NoSuchFile)?;
        self.files.insert(to.clone(), contents);
        if let Some(mode) = self.modes.remove(&from) {
            self.modes.insert(to.clone(), mode);
        }
        self.close(id, to.into()).await
    }
    async fn remove(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        if self.files.remove(&path).is_none() && !self.links.remove(&path) {
            return Err(StatusCode::NoSuchFile);
        }
        self.modes.remove(&path);
        self.close(id, path.into()).await
    }
    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        let prefix = format!("{path}/");
        if self
            .files
            .keys()
            .chain(&self.dirs)
            .chain(&self.links)
            .any(|p| p.starts_with(&prefix))
            || !self.dirs.remove(&path)
        {
            return Err(StatusCode::Failure);
        }
        self.close(id, path.into()).await
    }
    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        self.check_parent(&path)?;
        if path.ends_with("/拒绝") {
            return Err(StatusCode::PermissionDenied);
        }
        if self.exists(&path) {
            return Err(StatusCode::Failure);
        }
        self.dirs.insert(path.clone());
        self.close(id, path.into()).await
    }
    async fn open(
        &mut self,
        id: u32,
        path: String,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        self.check_parent(&path)?;
        if flags.contains(OpenFlags::WRITE) {
            assert!(flags.contains(OpenFlags::CREATE | OpenFlags::EXCLUDE));
            if self.exists(&path) {
                return Err(StatusCode::Failure);
            }
            self.files.insert(path.clone(), Vec::new());
        } else if !self.files.contains_key(&path) {
            return Err(StatusCode::NoSuchFile);
        }
        Ok(Handle {
            id,
            handle: path.into(),
        })
    }
    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        if self.reject_write && offset > 0 {
            return Err(StatusCode::PermissionDenied);
        }
        let file = self
            .files
            .get_mut(std::str::from_utf8(handle.as_bytes()).unwrap())
            .unwrap();
        assert_eq!(offset as usize, file.len());
        file.extend(data);
        self.close(id, handle).await
    }
    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        self.lstat(id, path).await
    }
    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        let (mode, len) = if let Some(data) = self.files.get(&path) {
            (0o100644, data.len() as u64)
        } else if self.dirs.contains(&path) {
            (0o040755, 0)
        } else if self.links.contains(&path) {
            (0o120777, 0)
        } else {
            return Err(StatusCode::NoSuchFile);
        };
        let attrs = FileAttributes {
            permissions: Some(
                self.modes
                    .get(&path)
                    .map_or(mode, |perm| (mode & !0o7777) | perm),
            ),
            size: Some(len),
            ..Default::default()
        };
        Ok(Attrs { id, attrs })
    }
    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let file = &self.files[std::str::from_utf8(handle.as_bytes()).unwrap()];
        if offset as usize >= file.len() {
            return Err(StatusCode::Eof);
        }
        let end = (offset as usize + len as usize).min(file.len());
        Ok(Data {
            id,
            data: file[offset as usize..end].to_vec(),
        })
    }
    async fn close(&mut self, id: u32, _: SftpHandle) -> Result<Status, StatusCode> {
        Ok(Status {
            id,
            status_code: StatusCode::Ok,
            error_message: String::new(),
            language_tag: String::new(),
        })
    }
}

#[tokio::test]
async fn dropped_files_skip_conflicts_keep_current_directory() -> Result<()> {
    let (client, server) = tokio::io::duplex(256 * 1024);
    russh_sftp::server::run(server, Directory::default()).await;
    let sftp = russh_sftp::client::SftpSession::new(client).await?;
    let (ui, mut events) = capture();
    let dir = data_dir().join("drop");
    std::fs::create_dir_all(&dir)?;
    let conflict = dir.join("已存在.txt");
    let data = dir.join("数据.bin");
    std::fs::write(&conflict, b"skip")?;
    std::fs::write(&data, b"dropped bytes")?;
    let mut drops = drag::Drops::default();
    let dropped = drops.event(wry::DragDropEvent::Drop {
        position: (100, 200),
        paths: vec![conflict.clone(), dir.clone(), data.clone()],
    });
    let message: Request = serde_json::from_value(json!({
        "id":1,"op":"fileDrop","token":dropped["token"],"path":"/home/test","current":"/home"
    }))?;
    let Some(Command::Files { request }) = drops.resolve(message.command)? else {
        panic!()
    };
    let (tx, rx) = mpsc::unbounded_channel();
    tx.send(request)?;
    drop(tx);
    timeout(
        Duration::from_secs(8),
        files::worker(ui, Some(sftp), rx, None),
    )
    .await?;
    let mut results = Vec::new();
    while let Some(event) = events.recv().await {
        results.push(event);
    }
    let kinds = results
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(kinds.iter().filter(|&&k| k == "uploadSkipped").count(), 1);
    assert!(!kinds.contains(&"uploadFailed"));
    assert_eq!(kinds.last(), Some(&"fileIdle"));
    let value = |kind: &str| &results.iter().find(|e| e["kind"] == kind).unwrap()["value"];
    assert!(results.iter().any(|e| e["kind"] == "complete"
        && e["value"]["name"] == "数据.bin"
        && e["value"]["total"] == 13));
    assert_eq!(
        value("uploadSummary"),
        &json!({"dir":"/home/test","summary":{"uploaded":3,"overwritten":0,"cancelled":false,"created":1,"merged":0,"failed":0,"skipped":1}})
    );
    assert_eq!(value("listing")["path"], "/home");
    std::fs::remove_file(conflict)?;
    std::fs::remove_file(data)?;
    Ok(())
}

#[tokio::test]
async fn recursive_upload_merges_and_preserves_empty_folders() -> Result<()> {
    let mut remote = Directory::default();
    remote.dirs.insert("/home/test/项目".into());
    remote
        .files
        .insert("/home/test/项目/保护.txt".into(), b"old".to_vec());
    remote
        .files
        .insert("/home/test/项目/冲突".into(), b"unchanged".to_vec());
    remote.links.insert("/home/test/项目/链接".into());
    let (client, server) = tokio::io::duplex(256 * 1024);
    russh_sftp::server::run(server, remote).await;
    let s = russh_sftp::client::SftpSession::new(client).await?;
    let (ui, mut events) = capture();
    let root = data_dir().join("项目");
    let dirs = ["子目录", "子目录/空目录", "拒绝", "冲突", "链接"];
    let contents = [
        ("保护.txt", "new"),
        ("数据.txt", "root"),
        ("子目录/数据.txt", "嵌套内容"),
        ("子目录/.hidden", "hidden"),
        ("子目录/空文件", ""),
        ("链接/禁止.txt", "ignored"),
        ("冲突/禁止.txt", "ignored"),
        ("拒绝/禁止.txt", "ignored"),
    ];
    std::fs::create_dir(&root)?;
    for dir in dirs {
        std::fs::create_dir(root.join(dir))?
    }
    for (file, body) in contents {
        std::fs::write(root.join(file), body)?
    }
    timeout(
        Duration::from_secs(10),
        files::upload_batch(&ui, &s, vec![root.clone()], String::new(), "/home".into()),
    )
    .await??;
    let mut log = Vec::new();
    while let Ok(event) = events.try_recv() {
        log.push(event)
    }
    let summary = log.iter().find(|e| e["kind"] == "uploadSummary").unwrap();
    assert_eq!(
        summary["value"]["summary"],
        json!({
            "uploaded":4,"overwritten":0,"cancelled":false,"created":2,"merged":1,"skipped":3,"failed":1
        }),
        "{log:?}"
    );
    assert_eq!(log.last().unwrap()["value"]["path"], "/home");
    assert!(!log.iter().any(|e| e["value"]["name"] == "禁止.txt"));
    assert!(s.metadata("/home/test/项目/子目录/空目录").await?.is_dir());
    assert!(
        s.symlink_metadata("/home/test/项目/链接")
            .await?
            .is_symlink()
    );
    for (file, expected) in [
        ("数据.txt", "root"),
        ("子目录/数据.txt", "嵌套内容"),
        ("子目录/.hidden", "hidden"),
        ("子目录/空文件", ""),
        ("保护.txt", "old"),
        ("冲突", "unchanged"),
    ] {
        assert_eq!(
            s.read(format!("/home/test/项目/{file}")).await?,
            expected.as_bytes()
        );
    }
    // Repeat the same upload. It must merge all folders without replacing any file.
    files::upload_batch(
        &ui,
        &s,
        vec![root.clone()],
        "/home/test".into(),
        "/home".into(),
    )
    .await?;
    let repeated = std::iter::from_fn(|| events.try_recv().ok())
        .find(|e| e["kind"] == "uploadSummary")
        .unwrap();
    assert_eq!(
        repeated["value"]["summary"],
        json!({
            "uploaded":0,"overwritten":0,"cancelled":false,"created":0,"merged":3,"skipped":7,"failed":1
        })
    );
    for (file, _) in contents {
        std::fs::remove_file(root.join(file))?
    }
    for dir in dirs.into_iter().rev() {
        std::fs::remove_dir(root.join(dir))?
    }
    std::fs::remove_dir(root)?;
    Ok(())
}

#[tokio::test]
async fn overwrite_conflicts_once_per_batch_and_cancel_next_batch() -> Result<()> {
    use files::upload::Choice;
    let base = "/home/test";
    let path = "/home/test/已存在.txt";
    let mut remote = Directory::default();
    remote.modes.insert(path.into(), 0o750);
    remote.dirs.insert("/home/test/nested".into());
    remote
        .files
        .insert("/home/test/nested/空文件".into(), b"old".to_vec());
    remote.links.insert("/home/test/nested/link".into());
    remote.dirs.insert("/home/test/nested/directory".into());
    let (client, server) = tokio::io::duplex(256 * 1024);
    russh_sftp::server::run(server, remote).await;
    let s = russh_sftp::client::SftpSession::new(client).await?;
    let dir = data_dir().join("replace-batch");
    let nested = dir.join("nested");
    std::fs::create_dir_all(&nested)?;
    let first = dir.join("已存在.txt");
    let data = vec![3_u8; 160_000];
    std::fs::write(&first, &data)?;
    std::fs::write(nested.join("空文件"), b"")?;
    std::fs::write(nested.join("link"), b"ignore")?;
    std::fs::write(nested.join("directory"), b"ignore")?;
    let (ui, mut events) = capture_with_decision(|v| {
        assert_eq!(v["path"], "/home/test/已存在.txt");
        if v["remoteSize"] == 8 {
            (Choice::Overwrite, true)
        } else {
            (Choice::Cancel, false)
        }
    });
    files::upload_batch(
        &ui,
        &s,
        vec![first.clone(), nested],
        base.into(),
        base.into(),
    )
    .await?;
    assert!(s.read(path).await? == data);
    assert_eq!(
        s.symlink_metadata(path).await?.permissions.unwrap() & 0o777,
        0o750
    );
    assert!(s.read("/home/test/nested/空文件").await?.is_empty());
    assert!(
        s.symlink_metadata("/home/test/nested/link")
            .await?
            .is_symlink()
    );
    assert!(
        s.symlink_metadata("/home/test/nested/directory")
            .await?
            .is_dir()
    );
    let log = std::iter::from_fn(|| events.try_recv().ok()).collect::<Vec<_>>();
    assert_eq!(
        log.iter().filter(|e| e["kind"] == "uploadConflict").count(),
        1
    );
    let summary = &log.iter().find(|e| e["kind"] == "uploadSummary").unwrap()["value"]["summary"];
    assert_eq!(summary["overwritten"], 2);
    assert_eq!(summary["skipped"], 2);
    assert_eq!(summary["failed"], 0);
    std::fs::write(&first, b"cancel me")?;
    let second = dir.join("next");
    std::fs::write(&second, b"new")?;
    files::upload_batch(&ui, &s, vec![first, second], base.into(), base.into()).await?;
    assert!(s.read(path).await? == data);
    assert!(s.symlink_metadata("/home/test/next").await.is_err());
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|e| e["kind"] == "uploadSummary" && e["value"]["summary"]["cancelled"] == true)
    );
    Ok(())
}

#[tokio::test]
async fn overwrite_preserves_original_on_partial_write_and_rename_failure() -> Result<()> {
    let dir = data_dir().join("replace-errors");
    std::fs::create_dir_all(&dir)?;
    let src = dir.join("已存在.txt");
    std::fs::write(&src, vec![0x51; 192_000])?;
    for failed_write in [true, false] {
        let remote = Directory {
            reject_write: failed_write,
            reject_replace: !failed_write,
            ..Directory::default()
        };
        let (client, server) = tokio::io::duplex(256 * 1024);
        russh_sftp::server::run(server, remote).await;
        let s = russh_sftp::client::SftpSession::new(client).await?;
        let (ui, mut events) = capture_with_decision(|_| (files::upload::Choice::Overwrite, false));
        files::upload_batch(
            &ui,
            &s,
            vec![src.clone()],
            "/home/test".into(),
            "/home/test".into(),
        )
        .await?;
        assert_eq!(s.read("/home/test/已存在.txt").await?, b"original");
        assert_eq!(s.read_dir("/home/test").await?.count(), 1);
        let log = std::iter::from_fn(|| events.try_recv().ok()).collect::<Vec<_>>();
        assert!(!log.iter().any(|e| e["kind"] == "complete"));
        let reason = log.iter().find(|e| e["kind"] == "uploadFailed").unwrap()["value"]["reason"]
            .as_str()
            .unwrap();
        assert!(
            reason.contains(if failed_write {
                "上传临时文件失败"
            } else {
                "已恢复原件"
            }),
            "{reason}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn sftp_binary_roundtrip_and_overwrite_guard() -> Result<()> {
    let (client, server) = tokio::io::duplex(256 * 1024);
    russh_sftp::server::run(server, Directory::default()).await;
    let s = russh_sftp::client::SftpSession::new(client).await?;
    let (ui, _) = capture();
    let dir = data_dir();
    let source = dir.join("数据.bin");
    let dest = dir.join("other.bin");
    let original: Vec<u8> = (0..350001).map(|i| (i % 251) as u8).collect();
    std::fs::write(&source, &original)?;
    for _ in 0..2 {
        files::upload_batch(
            &ui,
            &s,
            vec![source.clone()],
            "/home/test".into(),
            "/home/test".into(),
        )
        .await?;
        std::fs::write(&source, b"must not overwrite")?;
    }
    files::download(&ui, &s, "/home/test/数据.bin", &dest).await?;
    assert!(
        files::download(&ui, &s, "/home/test/数据.bin", &dest)
            .await
            .is_err()
    );
    assert!(std::fs::read(&dest)? == original);
    std::fs::remove_file(source)?;
    std::fs::remove_file(dest)?;
    Ok(())
}

#[tokio::test]
async fn sftp_context_actions_and_edit_conflict() -> Result<()> {
    use files::{
        actions::{Change::*, apply},
        editor::{Choice, Document},
    };
    let (client, server) = tokio::io::duplex(256 * 1024);
    russh_sftp::server::run(server, Directory::default()).await;
    let s = russh_sftp::client::SftpSession::new(client).await?;
    let (ui, mut events) = capture();
    let dir = "/home/test";
    let change = |name, op| apply(Some(&s), None, dir, name, op);
    change("空文件", Create).await?;
    assert!(change("空文件", Create).await.is_err());
    assert!(
        change(
            "空文件",
            Rename {
                to: "已存在.txt".into()
            }
        )
        .await
        .is_err()
    );
    change(
        "空文件",
        Rename {
            to: "new.txt".into(),
        },
    )
    .await?;
    change("new.txt", Chmod { mode: 0o640 }).await?;
    assert!(change("new.txt", Chmod { mode: 0o10000 }).await.is_err());
    let path = "/home/test/new.txt";
    let mut doc = Document::default();
    let mut concurrent = Document::default();
    for d in [&mut doc, &mut concurrent] {
        d.open(&ui, Some(&s), dir, "new.txt", Choice::Builtin)
            .await?;
        assert_eq!(events.recv().await.unwrap()["value"]["text"], "");
    }
    doc.save(Some(&s), "已修改".into()).await?;
    assert!(concurrent.save(Some(&s), "冲突".into()).await.is_err());
    assert_eq!(s.read(path).await?, "已修改".as_bytes());
    assert_eq!(
        s.symlink_metadata(path).await?.permissions.unwrap() & 0o7777,
        0o640
    );
    assert_eq!(s.read_dir(dir).await?.count(), 2);
    let delete = |p: &str| Delete {
        confirmed: p.into(),
        fast: false,
        directory: false,
    };
    assert!(change("new.txt", delete("/wrong")).await.is_err());
    change("new.txt", delete(path)).await?;
    assert!(s.symlink_metadata(path).await.is_err());
    assert_eq!(s.read("/home/test/已存在.txt").await?, b"original");
    Ok(())
}

#[tokio::test]
async fn folder_download_and_postorder_delete() -> Result<()> {
    use files::actions::{Change, apply, download_folder};
    let (client, server) = tokio::io::duplex(256 * 1024);
    let mut remote = Directory::default();
    let root = "/home/test/目录";
    remote.dirs.extend([
        root.to_owned(),
        format!("{root}/空目录"),
        format!("{root}/child"),
    ]);
    remote
        .files
        .insert(format!("{root}/child/test"), b"nested".to_vec());
    remote.links.insert("/home/test/link".into());
    russh_sftp::server::run(server, remote).await;
    let s = russh_sftp::client::SftpSession::new(client).await?;
    let (ui, _) = capture();
    let local = data_dir().join("下载目录");
    assert_eq!(
        download_folder(&ui, &s, root.into(), local.clone()).await?,
        1
    );
    assert!(local.join("空目录").is_dir());
    assert_eq!(std::fs::read(local.join("child/test"))?, b"nested");
    assert!(download_folder(&ui, &s, root.into(), local).await.is_err());
    for (name, directory) in [("目录", true), ("link", false)] {
        apply(
            Some(&s),
            None,
            "/home/test",
            name,
            Change::Delete {
                confirmed: format!("/home/test/{name}"),
                fast: false,
                directory,
            },
        )
        .await?;
    }
    assert!(s.symlink_metadata(root).await.is_err());
    assert_eq!(s.read_dir("/home/test").await?.count(), 1);
    Ok(())
}

#[tokio::test]
async fn local_context_actions_and_ssh_archive_stream() -> Result<()> {
    use files::{
        actions::{Change::*, apply},
        editor::{Choice, Document},
        pack,
    };
    let (ui, _) = capture();
    let dir = data_dir();
    let path = dir.to_str().unwrap();
    let folder = dir.join("目录");
    std::fs::create_dir(&folder)?;
    let local = |name, op| apply(None, None, folder.to_str().unwrap(), name, op);
    local("sample", Create).await?;
    local(
        "sample",
        Rename {
            to: "notes.txt".into(),
        },
    )
    .await?;
    let file = folder.join("notes.txt");
    std::fs::write(&file, b"old\r\n")?;
    local("notes.txt", Readonly { enabled: true }).await?;
    assert!(file.metadata()?.permissions().readonly());
    local("notes.txt", Readonly { enabled: false }).await?;
    let mut doc = Document::default();
    doc.open(
        &ui,
        None,
        folder.to_str().unwrap(),
        "notes.txt",
        Choice::Builtin,
    )
    .await?;
    doc.save(None, "local\n".into()).await?;
    assert_eq!(std::fs::read(file)?, b"local\r\n");
    let fixture = dir.join("fixture.tar.gz");
    pack::create(&ui, None, path, "目录", &fixture).await?;
    assert!(
        pack::create(&ui, None, path, "目录", &fixture)
            .await
            .is_err()
    );
    apply(
        None,
        None,
        path,
        "目录",
        Delete {
            confirmed: folder.to_string_lossy().into(),
            directory: true,
            fast: false,
        },
    )
    .await?;
    assert!(!folder.exists());

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let config = server::Config {
        keys: vec![PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?],
        ..Default::default()
    };
    let task = tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        server::run_stream(Arc::new(config), sock, Fixture::default())
            .await
            .unwrap()
            .await
    });
    let (trust, answer) = oneshot::channel();
    trust.send(true).unwrap();
    let target = serde_json::from_value(
        json!({"host":"127.0.0.1","port":port,"user":"test","password":"fixture","key":"","monitor":false}),
    )?;
    let handle = ssh::login(&ui, target, answer).await?;
    let received = dir.join("received.tar.gz");
    timeout(Duration::from_secs(10), async {
        pack::remove(&handle, "/home/test", "目录", true).await?;
        assert!(
            pack::remove(&handle, "/home/test", "拒绝", false)
                .await
                .is_err()
        );
        pack::create(&ui, Some(&handle), "/home/test", "目录", &received).await?;
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    assert_eq!(std::fs::read(received)?, std::fs::read(fixture)?);
    task.abort();
    Ok(())
}

#[tokio::test]
async fn ssh_loopback_pty_sftp_and_metrics() -> Result<()> {
    loopback(String::new()).await
}

#[tokio::test]
async fn ssh_loopback_key_login() -> Result<()> {
    let path = data_dir().join("fixture_ed25519");
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?
        .write_openssh_file(&path, russh::keys::ssh_key::LineEnding::LF)?;
    let result = loopback(path.to_string_lossy().into_owned()).await;
    std::fs::remove_file(path)?;
    result
}

#[tokio::test]
async fn login_saves_only_accepted_password_and_can_reuse_it() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let config = Arc::new(server::Config {
        keys: vec![PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?],
        ..Default::default()
    });
    let server = tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let cfg = config.clone();
            tokio::spawn(async move {
                if let Ok(session) = server::run_stream(cfg, sock, Fixture::default()).await {
                    let _ = session.await;
                }
            });
        }
    });
    let profile = json!({"host":"127.0.0.1","port":port,"user":"test","passwordId":format!("{:032x}",rand::random::<u128>()),"key":"","monitor":false});
    let account: credentials::Account = serde_json::from_value(profile.clone())?;
    let slot = account.slot()?.unwrap();
    let (ui, mut events) = capture();
    let result = timeout(Duration::from_secs(15), async {
        for (password, ok) in [("fixture", true), ("invalid-test", false), ("", true)] {
            let mut data = profile.clone();
            data["password"] = json!(password);
            let (trust, answer) = oneshot::channel();
            trust.send(true).unwrap();
            let outcome = ssh::login(&ui, serde_json::from_value(data)?, answer).await;
            assert_eq!(outcome.is_ok(), ok);
            assert_eq!(slot.read()?.unwrap().as_str(), "fixture");
        }
        let mut wrote = 0;
        while let Ok(event) = events.try_recv() {
            assert!(!event.to_string().contains("fixture"));
            if event["kind"] == "passwordSaved" {
                wrote += 1;
            }
        }
        assert_eq!(wrote, 1);
        Ok::<_, anyhow::Error>(())
    })
    .await;
    server.abort();
    account.forget()?;
    result?
}

async fn loopback(identity: String) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let fp = key
        .public_key()
        .fingerprint(russh::keys::HashAlg::Sha256)
        .to_string();
    let config = server::Config {
        keys: vec![key],
        ..Default::default()
    };
    let server = tokio::spawn(async move {
        let (sock, _) = listener.accept().await.unwrap();
        server::run_stream(Arc::new(config), sock, Fixture::default())
            .await
            .unwrap()
            .await
    });
    let (ui, mut events) = capture();
    let (tx, rx) = mpsc::unbounded_channel();
    let (trust, answer) = oneshot::channel();
    let mut trust = Some(trust);
    let target = serde_json::from_value(
        json!({"host":"127.0.0.1","port":port,"user":"test","password":if identity.is_empty(){"fixture"}else{""},"key":identity,"monitor":true}),
    )?;
    let client = tokio::spawn(ssh::run(ui, target, SIZE, rx, answer));
    let (mut echo, mut files, mut stats) = (false, false, false);
    timeout(Duration::from_secs(12), async {
        while let Some(event) = events.recv().await {
            let value = &event["value"];
            match event["kind"].as_str().unwrap() {
                "verify" => {
                    assert_eq!(value["fingerprint"], fp);
                    trust.take().unwrap().send(true).unwrap();
                }
                "ready" => {
                    tx.send(Command::Input {
                        data: "echo".into(),
                    })?;
                    tx.send(Command::Files {
                        request: files::Request::List {
                            path: String::new(),
                        },
                    })?;
                }
                "data" => {
                    assert_eq!(*value, STANDARD.encode("echo"));
                    echo = true
                }
                "listing" => {
                    assert_eq!(value["entries"][0]["name"], "已存在.txt");
                    files = true
                }
                "stats" => {
                    assert_eq!(value["host"], "fixture");
                    stats = true
                }
                "monitorError" | "fileError" => panic!("{value}"),
                _ => {}
            }
            if echo && files && stats {
                break;
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    drop(tx);
    client.await??;
    server.abort();
    assert!(echo && files && stats && trust.is_none());
    Ok(())
}

#[test]
#[ignore = "Requires a Windows desktop and WebView2. Uses only static display fixtures."]
fn render_workbench() -> Result<()> {
    use tao::platform::{run_return::EventLoopExtRunReturn, windows::EventLoopBuilderExtWindows};
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use windows::{
        Win32::{
            System::Com::{STGM_CREATE, STGM_SHARE_EXCLUSIVE, STGM_WRITE},
            UI::Shell::SHCreateStreamOnFileEx,
        },
        core::HSTRING,
    };
    use wry::WebViewExtWindows;

    let mut events = EventLoopBuilder::<String>::with_user_event()
        .with_any_thread(true)
        .build();
    let proxy = events.create_proxy();
    let sender = proxy.clone();
    let window = WindowBuilder::new()
        .with_visible(false)
        .with_inner_size(LogicalSize::new(1380, 880))
        .build(&events)?;
    let mut context = WebContext::new(Some(data_dir().join("web")));
    let view = webview(&mut context)
        .with_drag_drop_handler(|_| true)
        .with_ipc_handler(move |req| {
            let _ = sender.send_event(req.body().clone());
        })
        .build(&window)?;
    let began = Instant::now();
    let mut captured = false;
    let mut done = false;
    let mut cursor_reply = false;
    let mut file_request = false;
    let mut rendered = false;
    let mut folder_request = false;
    let mut folder_ui = false;
    let mut menu_ui = false;
    let mut quick_ui = false;
    let mut chmod_request = false;
    let mut submenu_upload = false;
    let mut drop_results = Vec::new();
    let mut upload_answers = Vec::new();
    let mut start = None;
    let menu_preview = std::env::var_os("RUSTSHELL_MENU_PREVIEW").is_some();
    let password_preview = std::env::var_os("RUSTSHELL_PASSWORD_PREVIEW").is_some();
    let quick_preview = std::env::var_os("RUSTSHELL_QUICK_PREVIEW").is_some();
    let upload_preview = std::env::var_os("RUSTSHELL_UPLOAD_PREVIEW").is_some();
    let path = std::env::current_dir()?.join(if upload_preview {
        "target/upload-preview.png"
    } else if quick_preview {
        "target/quick-preview.png"
    } else if password_preview {
        "target/password-preview.png"
    } else if menu_preview {
        "target/menu-preview.png"
    } else {
        "target/ui-smoke.png"
    });
    events.run_return(|event, _, flow| {
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100));
        if let Event::UserEvent(message) = event {
            if message == "done" {
                done = true;
                *flow = ControlFlow::Exit;
                return;
            }
            if message == "rendered" {
                rendered = true;
            } else if message == "folder-ui-ok" {
                folder_ui = true;
            } else if message == "menu-ok" {
                menu_ui = true;
                view.evaluate_script(include_str!("../ui/password-fixture.js")).unwrap();
            } else if message=="password-ui-ok" {
                view.evaluate_script(include_str!("../ui/quick-fixture.js")).unwrap();
            } else if message=="quick-ui-ok" {
                quick_ui=true;
                start=Some(Instant::now());
                if upload_preview{
                    view.evaluate_script(include_str!("../ui/menu-fixture.js")).unwrap();
                    view.evaluate_script(r#"dismissMenu();handleFile(active,'uploadConflict',{token:444,local:'D:\\projects\\web\\assets\\app.js',path:'/home/dev/assets/app.js',localSize:48326,remoteSize:30246,localTime:1797821400,remoteTime:1797530400})"#).unwrap();
                }else if quick_preview{
                    view.evaluate_script("showQuickPreview()").unwrap();
                }else if password_preview{
                    view.evaluate_script("openConnection({alias:'开发服务器',user:'dev',host:'example.test',port:22});$('rememberPassword').click()").unwrap();
                }else if menu_preview {
                    view.evaluate_script(include_str!("../ui/menu-fixture.js"))
                        .unwrap();
                    start = Some(Instant::now());
                }
            } else if let Some(err) = message.strip_prefix("menu-failed:") {
                panic!("{err}");
            } else {
                let request: Request = serde_json::from_str(&message).unwrap();
                match request.command {
                    Command::ForgetPassword {profile,token}=>{
                        assert_eq!(profile.host,"example.test");
                        assert!(profile.slot().unwrap().is_some());
                        view.evaluate_script(&format!("receive({})",json!({"id":0,"kind":"passwordForgotten","value":{"token":token,"error":null}}))).unwrap();
                    }
                    Command::Start { .. } if start.is_none() => {
                        view.evaluate_script(include_str!("../ui/fixture.js"))
                            .unwrap();
                        view.evaluate_script(include_str!("../ui/drag-fixture.js"))
                            .unwrap();
                        start = Some(Instant::now());
                    }
                    Command::Input { data } if data.starts_with("\x1b[") && data.ends_with('R') => {
                        cursor_reply = true
                    }
                    Command::Files {
                        request: files::Request::List { .. },
                    } => file_request = true,
                    Command::Files {
                        request:
                            files::Request::Upload {
                                folders: true,
                                path,
                                ..
                            },
                    } if path == "/home/test" => folder_request = true,
                    Command::Files {
                        request:
                            files::Request::Upload {
                                folders: true,
                                path,
                                current: Some(current),
                            },
                    } if path == "/home/test/文档" && current == "/home/test" => {
                        submenu_upload = true
                    }
                    Command::Files {
                        request:
                            files::Request::Manage {
                                path,
                                name,
                                change: files::actions::Change::Chmod { mode: 0o4754 },
                            },
                    } if path == "/home/test" && name == "文档" => chmod_request = true,
                    Command::UploadDecision {token,choice,apply_all}=>{
                        use files::upload::Choice;
                        assert_eq!(request.id,1);
                        let action=match choice{Choice::Overwrite=>"overwrite",Choice::Skip=>"skip",Choice::Cancel=>"cancel"};
                        upload_answers.push((token,action,apply_all));
                    }
                    Command::FileDrop { token, path, .. } => drop_results.push((token, path)),
                    _ => {}
                }
            }
        }
        if !captured && quick_ui && start.is_some_and(|t| t.elapsed() > Duration::from_millis(900)) {
            captured = true;
            let sender = proxy.clone();
            // The COM stream and WebView are created on this test's UI thread.
            unsafe {
                let stream = SHCreateStreamOnFileEx(
                    &HSTRING::from(path.as_os_str()),
                    (STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE).0,
                    0,
                    true,
                    None,
                )
                .unwrap();
                let callback = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    result?;
                    let _ = sender.send_event("done".to_string());
                    Ok(())
                }));
                view.webview()
                    .CapturePreview(
                        COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                        &stream,
                        &callback,
                    )
                    .unwrap();
            }
        }
        if began.elapsed() > Duration::from_secs(12) {
            *flow = ControlFlow::Exit
        }
    });
    assert!(
        done,
        "render timed out, initial frame loaded: {}",
        start.is_some()
    );
    assert!(
        rendered && file_request && cursor_reply,
        "rendered={rendered}, file_request={file_request}, cursor_reply={cursor_reply}"
    );
    assert!(
        folder_ui && folder_request,
        "folder_ui={folder_ui}, folder_request={folder_request}"
    );
    assert!(
        menu_ui && submenu_upload && chmod_request,
        "menu={menu_ui}, upload={submenu_upload}, chmod={chmod_request}"
    );
    assert_eq!(
        upload_answers,
        vec![
            (101, "overwrite", true),
            (102, "skip", false),
            (103, "cancel", false)
        ]
    );
    assert_eq!(
        drop_results,
        vec![
            (1, None),
            (2, Some("/home/test".into())),
            (3, Some("/home/test/文档".into())),
            (4, Some("/home/test/文档".into())),
            (5, Some("/home".into())),
            (6, Some("/home/test".into())),
            (7, None)
        ]
    );
    Ok(())
}
