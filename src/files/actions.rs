use super::{SftpSession, Ui, download, join, valid_name};
use crate::ssh::Handle;
use anyhow::{Context, Result, bail, ensure};
use russh_sftp::{
    client::error::Error,
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use serde::Deserialize;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use tokio::{fs, io::AsyncWriteExt};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    Create,
    Rename {
        to: String,
    },
    Delete {
        confirmed: String,
        fast: bool,
        directory: bool,
    },
    Chmod {
        mode: u32,
    },
    Readonly {
        enabled: bool,
    },
}

pub fn windows_name(name: &str) -> Result<()> {
    valid_name(name)?;
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    ensure!(
        !name.ends_with([' ', '.'])
            && !name.contains(['<', '>', '"', '|', '?', '*'])
            && !matches!(
                base.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            && !["COM", "LPT"]
                .iter()
                .any(
                    |p| base.strip_prefix(p).is_some_and(|n| n.chars().count() == 1
                        && n.contains([
                            '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '¹', '²', '³'
                        ]))
                ),
        "Windows 不支持此名称 {name}"
    );
    Ok(())
}

// Mutation targets must be single children of an absolute directory, never a root.
pub fn target(parent: &str, name: &str, remote: bool) -> Result<String> {
    if remote {
        ensure!(
            parent.starts_with('/')
                && !parent.contains(char::is_control)
                && !parent.split('/').any(|part| matches!(part, "." | "..")),
            "远端目录无效"
        );
    } else {
        ensure!(
            Path::new(parent).is_absolute()
                && !parent
                    .split(['\\', '/'])
                    .any(|part| matches!(part, "." | "..")),
            "本地目录无效"
        );
    }
    join(parent, name, remote)
}

fn rename_local(src: &str, dst: &str) -> Result<()> {
    fn wide(path: &str) -> Vec<u16> {
        std::ffi::OsStr::new(path)
            .encode_wide()
            .chain(Some(0))
            .collect()
    }
    let (src, dst) = (wide(src), wide(dst));
    // Both buffers remain valid through the call. MoveFileW refuses existing destinations.
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(src.as_ptr(), dst.as_ptr()) }
        == 0
    {
        return Err(std::io::Error::last_os_error()).context("重命名失败，请检查是否重名");
    }
    Ok(())
}

pub async fn apply(
    s: Option<&SftpSession>,
    ssh: Option<&Handle>,
    parent: &str,
    name: &str,
    change: Change,
) -> Result<&'static str> {
    let path = target(parent, name, s.is_some())?;
    match change {
        Change::Create => {
            if let Some(s) = s {
                let mut out = s
                    .open_with_flags(
                        path,
                        OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                    )
                    .await
                    .context("新建失败，请检查权限或是否同名")?;
                out.shutdown().await?;
            } else {
                fs::File::create_new(path).await?;
            }
            Ok("已新建文件")
        }
        Change::Rename { to } => {
            let dest = target(parent, &to, s.is_some())?;
            ensure!(dest != path, "名称未改变");
            if let Some(s) = s {
                match s.symlink_metadata(dest.as_str()).await {
                    Ok(_) => bail!("已存在同名文件或文件夹"),
                    Err(Error::Status(status)) if status.status_code == StatusCode::NoSuchFile => {}
                    Err(e) => return Err(e).context("无法检查新名称"),
                }
                s.rename(path, dest).await.context("重命名失败")?;
            } else {
                tokio::task::spawn_blocking(move || rename_local(&path, &dest)).await??;
            }
            Ok("已重命名")
        }
        Change::Delete {
            confirmed,
            fast,
            directory,
        } => {
            ensure!(confirmed == path, "删除目标已改变，请重新选择");
            if let Some(s) = s {
                let kind = s.symlink_metadata(path.as_str()).await?.file_type();
                ensure!(kind.is_dir() == directory, "目标类型已变化，请先刷新");
                if fast {
                    let handle = ssh.context("仅 SSH 会话支持快速删除")?;
                    super::pack::remove(handle, parent, name, directory).await?;
                } else {
                    remove_remote(s, path).await?;
                }
            } else {
                ensure!(!fast, "本地会话不支持 rm");
                let meta = fs::symlink_metadata(&path).await?;
                ensure!(
                    meta.is_dir() == directory && !meta.is_symlink(),
                    "本地链接或类型发生变化，已停止删除"
                );
                if directory {
                    fs::remove_dir_all(&path).await?
                } else {
                    fs::remove_file(&path).await?
                }
            }
            Ok("已删除")
        }
        Change::Chmod { mode } => {
            let s = s.context("仅远端支持 Unix 权限")?;
            ensure!(mode <= 0o7777, "权限必须在 0000 到 7777 之间");
            let attrs = s.symlink_metadata(path.as_str()).await?;
            ensure!(!attrs.is_symlink(), "不修改链接目标权限");
            s.set_metadata(
                path,
                FileAttributes {
                    permissions: Some(mode),
                    ..Default::default()
                },
            )
            .await?;
            Ok("已更新权限")
        }
        Change::Readonly { enabled } => {
            ensure!(s.is_none(), "只读属性仅用于本地文件");
            let m = fs::symlink_metadata(&path).await?;
            ensure!(m.is_file(), "仅可修改本地普通文件只读属性");
            let mut permissions = m.permissions();
            permissions.set_readonly(enabled);
            fs::set_permissions(path, permissions).await?;
            Ok("已更新只读属性")
        }
    }
}

// Post-order traversal. A symbolic link is unlinked without entering its target.
async fn remove_remote(s: &SftpSession, path: String) -> Result<()> {
    let mut stack = vec![(path, false)];
    while let Some((path, visited)) = stack.pop() {
        if visited {
            s.remove_dir(path.as_str())
                .await
                .with_context(|| format!("未能删除目录 {path}"))?;
        } else if s.symlink_metadata(path.as_str()).await?.is_dir() {
            let entries = s.read_dir(path.as_str()).await?;
            stack.push((path.clone(), true));
            for item in entries {
                stack.push((target(&path, &item.file_name(), true)?, false));
            }
        } else {
            s.remove_file(path.as_str())
                .await
                .with_context(|| format!("未能删除 {path}"))?;
        }
    }
    Ok(())
}

pub async fn download_folder(
    ui: &Ui,
    s: &SftpSession,
    path: String,
    dest: PathBuf,
) -> Result<usize> {
    let mut stack = vec![(path, dest)];
    let mut count = 0;
    let mut skipped = 0;
    while let Some((dir, local)) = stack.pop() {
        // Only populate newly created directories. Don't write through an existing junction.
        fs::create_dir(&local)
            .await
            .context("无法新建下载目录，请选择没有同名项的位置")?;
        for entry in s.read_dir(dir.as_str()).await? {
            let name = entry.file_name();
            if windows_name(&name).is_err() {
                skipped += 1;
                continue;
            }
            let path = target(&dir, &name, true)?;
            let dest = local.join(&name);
            let meta = s.symlink_metadata(path.as_str()).await?;
            if meta.is_dir() {
                stack.push((path, dest))
            } else if meta.is_regular() {
                download(ui, s, &path, &dest).await?;
                count += 1
            } else {
                skipped += 1
            }
        }
    }
    if skipped > 0 {
        bail!("已下载 {count} 个文件，跳过 {skipped} 个链接、特殊文件或 Windows 不支持的名称")
    }
    Ok(count)
}
