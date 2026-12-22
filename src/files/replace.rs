use super::{SftpSession, actions};
use anyhow::{Context, Result, ensure};
use russh_sftp::{
    client::fs::File,
    protocol::{FileAttributes, OpenFlags},
};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        ".rustshell-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

// Both the editor and uploads write a private sibling file before swapping it in.
pub(super) async fn remote(
    s: &SftpSession,
    dir: &str,
    path: &str,
    original: &FileAttributes,
    size: u64,
    write: impl AsyncFnOnce(File) -> Result<()>,
) -> Result<()> {
    ensure!(original.is_regular(), "仅允许替换普通文件");
    let mode = original
        .permissions
        .context("无法取得原有权限，已停止替换")?
        & 0o777;
    let tmp = actions::target(dir, &unique(), true)?;
    let output = s
        .open_with_flags_and_attributes(
            tmp.as_str(),
            OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::EXCLUDE,
            FileAttributes {
                permissions: Some(0o600),
                ..Default::default()
            },
        )
        .await
        .context("无法在原目录创建临时文件")?;
    let result: Result<()> = async {
        write(output).await?;
        let staged = s.symlink_metadata(tmp.as_str()).await?;
        ensure!(
            staged.is_regular() && staged.size == Some(size),
            "临时文件大小或类型异常，已停止替换"
        );
        s.set_metadata(
            tmp.as_str(),
            FileAttributes {
                permissions: Some(mode),
                ..Default::default()
            },
        )
        .await
        .context("不能保留原有权限，已停止替换")?;
        let current = s
            .symlink_metadata(path)
            .await
            .context("无法重新检查原文件，已停止替换")?;
        ensure!(
            current.is_regular()
                && current.size == original.size
                && current.mtime == original.mtime
                && current.permissions == original.permissions
                && current.uid == original.uid
                && current.gid == original.gid,
            "远端文件已变更，已停止替换，请刷新后重试"
        );
        if !s.posix_rename(tmp.as_str(), path).await? {
            // Plain SFTP v3 rename requires a vacant destination. Keep the original
            // recoverable throughout the two renames, including on a failed rollback.
            let backup = actions::target(dir, &format!("{}.bak", unique()), true)?;
            s.rename(path, backup.as_str())
                .await
                .with_context(|| format!("无法移动原件，请检查 {path} 和 {backup}"))?;
            if let Err(err) = s.rename(tmp.as_str(), path).await {
                s.rename(backup.as_str(), path)
                    .await
                    .with_context(|| format!("替换未完成，请检查原件备份 {backup}"))?;
                return Err(err).context("替换失败，已恢复原件");
            }
            s.remove_file(backup.as_str())
                .await
                .with_context(|| format!("已替换，但原件副本仍在 {backup}"))?;
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = s.remove_file(tmp).await;
    }
    result
}
