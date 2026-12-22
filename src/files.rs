pub(crate) mod actions;
pub(crate) mod editor;
pub(crate) mod pack;
mod replace;
pub(crate) mod upload;
use crate::{Ui, local};
use anyhow::{Context, Result, ensure};
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::{Instant, UNIX_EPOCH},
};
use tokio::{
    fs,
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Request {
    List {
        path: String,
    },
    Mkdir {
        path: String,
        name: String,
    },
    Manage {
        path: String,
        name: String,
        change: actions::Change,
    },
    Edit {
        path: String,
        name: String,
        editor: editor::Choice,
    },
    PickEditor,
    ImportEdit,
    SaveEdit {
        text: String,
    },
    CancelEdit,
    Archive {
        path: String,
        name: String,
    },
    Preview {
        path: String,
    },
    Upload {
        path: String,
        current: Option<String>,
        #[serde(default)]
        folders: bool,
    },
    #[serde(skip)]
    Dropped {
        path: String,
        current: String,
        sources: Vec<PathBuf>,
    },
    Download {
        path: String,
    },
}

#[derive(Serialize)]
struct Entry {
    name: String,
    dir: bool,
    link: bool,
    size: u64,
    modified: u64,
    mode: String,
}

#[derive(Serialize)]
struct Listing {
    path: String,
    entries: Vec<Entry>,
}

fn valid_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && !matches!(name, "." | "..")
            && !name.contains(['/', '\\', ':', '\0'])
            && !name.contains(char::is_control),
        "名称无效"
    );
    Ok(())
}

fn join(dir: &str, name: &str, remote: bool) -> Result<String> {
    valid_name(name)?;
    if remote {
        Ok(format!("{}/{}", dir.trim_end_matches('/'), name))
    } else {
        actions::windows_name(name)?;
        Ok(Path::new(dir).join(name).to_string_lossy().into_owned())
    }
}

fn local_path(path: &str) -> PathBuf {
    if path.is_empty() || path == "~" {
        local::home()
    } else {
        PathBuf::from(path)
    }
}

fn local_list(path: String) -> Result<Listing> {
    let dir = local_path(&path);
    let mut entries = Vec::new();
    for item in std::fs::read_dir(&dir)?.flatten() {
        let Ok(m) = item.metadata() else { continue };
        let link = m.is_symlink();
        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        entries.push(Entry {
            name,
            link,
            dir: m.is_dir() || (link && item.path().is_dir()),
            size: m.len(),
            modified: m
                .modified()
                .ok()
                .and_then(|v| v.duration_since(UNIX_EPOCH).ok())
                .map(|v| v.as_secs())
                .unwrap_or(0),
            mode: if m.permissions().readonly() {
                "只读"
            } else {
                "常规"
            }
            .into(),
        });
    }
    Ok(Listing {
        path: std::path::absolute(dir)?.to_string_lossy().into_owned(),
        entries,
    })
}

async fn list(sftp: Option<&SftpSession>, path: String) -> Result<Listing> {
    let Some(s) = sftp else {
        return tokio::task::spawn_blocking(move || local_list(path)).await?;
    };
    let path = s
        .canonicalize(if path.is_empty() || path == "~" {
            "."
        } else {
            &path
        })
        .await?;
    let mut entries = Vec::new();
    for item in s.read_dir(path.clone()).await? {
        let name = item.file_name();
        if name.contains(['/', '\0']) || name == ".." || name == "." {
            continue;
        }
        let m = item.metadata();
        entries.push(Entry {
            name,
            dir: item.file_type().is_dir(),
            link: item.file_type().is_symlink(),
            size: m.len(),
            modified: m.mtime.unwrap_or_default() as u64,
            mode: m
                .permissions
                .map(|p| format!("{:04o}", p & 0o7777))
                .unwrap_or_default(),
        });
    }
    Ok(Listing { path, entries })
}

async fn copy_with_progress(
    ui: &Ui,
    name: &str,
    total: u64,
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
) -> Result<()> {
    let mut buf = vec![0; 64 * 1024];
    let mut done = 0;
    let mut last = Instant::now();
    ui.emit("progress", json!({"name":name,"total":total,"done":0}));
    loop {
        let n = input.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n]).await?;
        done += n as u64;
        if last.elapsed().as_millis() > 150 {
            ui.emit("progress", json!({"name":name,"total":total,"done":done}));
            last = Instant::now();
        }
    }
    output.shutdown().await?;
    ensure!(done == total, "传输期间文件大小发生变化，请核对目标文件");
    Ok(())
}

pub(super) async fn download(ui: &Ui, s: &SftpSession, path: &str, dst: &Path) -> Result<()> {
    let name = path.rsplit('/').next().unwrap_or_default();
    valid_name(name)?;
    let meta = s.metadata(path).await?;
    ensure!(meta.file_type().is_file(), "仅支持下载普通文件");
    let input = s.open(path).await?;
    let output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(dst)
        .await
        .context("无法创建本地文件，请选择未使用的文件名")?;
    copy_with_progress(ui, name, meta.len(), input, output)
        .await
        .context("下载中断，本地文件可能不完整")?;
    ui.emit("complete", json!({"name":name,"total":meta.len()}));
    Ok(())
}

pub(super) async fn upload_batch(
    ui: &Ui,
    s: &SftpSession,
    sources: Vec<PathBuf>,
    path: String,
    current: String,
) -> Result<()> {
    let dir = if path.is_empty() {
        s.canonicalize(".").await?
    } else {
        path
    };
    ensure!(
        dir.starts_with('/') && current.starts_with('/'),
        "请选择有效的远端目录"
    );
    let summary = upload::tree(ui, s, sources, &dir).await?;
    ui.emit("uploadSummary", json!({"dir":dir,"summary":summary}));
    if summary.uploaded > 0 || summary.created > 0 {
        ui.emit(
            "listing",
            list(Some(s), current).await.context("上传后刷新目录失败")?,
        );
    }
    Ok(())
}

async fn perform(
    ui: &Ui,
    sftp: Option<&SftpSession>,
    req: Request,
    ssh: Option<&crate::ssh::Handle>,
    edit: &mut editor::Document,
) -> Result<()> {
    match req {
        Request::List { path } => ui.emit("listing", list(sftp, path).await?),
        Request::Manage { path, name, change } => {
            let result = actions::apply(sftp, ssh, &path, &name, change).await;
            if let Ok(listing) = list(sftp, path).await {
                ui.emit("listing", listing)
            }
            ui.emit("fileNotice", result?);
        }
        Request::Archive { path, name } => pack::save(ui, sftp, ssh, &path, &name).await?,
        Request::Edit { path, name, editor } => edit.open(ui, sftp, &path, &name, editor).await?,
        Request::PickEditor => editor::pick(ui).await?,
        Request::ImportEdit => edit.import(ui).await?,
        Request::SaveEdit { text } => {
            let dir = edit.save(sftp, text).await?;
            match list(sftp, dir).await {
                Ok(listing) => {
                    ui.emit("listing", listing);
                    ui.emit("fileNotice", "文件已保存");
                }
                Err(err) => ui.emit("fileNotice", format!("文件已保存，目录刷新失败 · {err}")),
            }
        }
        Request::CancelEdit => *edit = editor::Document::default(),
        Request::Mkdir { path, name } => {
            let dest = join(&path, &name, sftp.is_some())?;
            if let Some(s) = sftp {
                s.create_dir(dest).await?
            } else {
                fs::create_dir(dest).await?
            }
            ui.emit("listing", list(sftp, path).await?);
        }
        Request::Preview { path } => {
            let mut buf = Vec::new();
            const LIMIT: u64 = 128 * 1024;
            if let Some(s) = sftp {
                ensure!(
                    s.metadata(path.clone()).await?.file_type().is_file(),
                    "仅支持预览普通文件"
                );
                s.open(path.clone())
                    .await?
                    .take(LIMIT + 1)
                    .read_to_end(&mut buf)
                    .await?;
            } else {
                fs::File::open(&path)
                    .await?
                    .take(LIMIT + 1)
                    .read_to_end(&mut buf)
                    .await?;
            }
            ensure!(buf.len() <= LIMIT as usize, "预览上限为 128 KB");
            ensure!(!buf.contains(&0), "不支持预览二进制文件");
            let text = String::from_utf8(buf).context("仅支持 UTF-8 文本")?;
            ui.emit("preview", json!({"path":path,"text":text}));
        }
        Request::Upload {
            path,
            folders,
            current,
        } => {
            let s = sftp.context("请先连接 SSH")?;
            let Some(sources) = tokio::task::spawn_blocking(move || {
                let dialog = rfd::FileDialog::new();
                if folders {
                    dialog.set_title("选择要递归上传的文件夹").pick_folders()
                } else {
                    dialog.set_title("选择要上传的文件").pick_files()
                }
            })
            .await?
            else {
                return Ok(());
            };
            upload_batch(ui, s, sources, path.clone(), current.unwrap_or(path)).await?;
        }
        Request::Dropped {
            path,
            current,
            sources,
        } => {
            upload_batch(ui, sftp.context("请先连接 SSH")?, sources, path, current).await?;
        }
        Request::Download { path } => {
            let s = sftp.context("请先连接 SSH")?;
            let name = path.rsplit('/').next().unwrap_or_default().to_string();
            actions::windows_name(&name)?;
            let kind = s.symlink_metadata(path.as_str()).await?.file_type();
            if kind.is_dir() {
                let root = tokio::task::spawn_blocking(|| {
                    rfd::FileDialog::new()
                        .set_title("选择下载位置，将保留整个文件夹")
                        .pick_folder()
                })
                .await?;
                if let Some(root) = root {
                    let files = actions::download_folder(ui, s, path, root.join(name)).await?;
                    ui.emit("fileNotice", format!("目录下载完成，共 {files} 个文件"));
                }
                return Ok(());
            }
            ensure!(kind.is_file(), "仅支持下载普通文件和目录");
            let suggested = name.clone();
            let Some(dst) = tokio::task::spawn_blocking(move || {
                rfd::FileDialog::new()
                    .set_title("另存为新文件")
                    .set_file_name(suggested)
                    .save_file()
            })
            .await?
            else {
                return Ok(());
            };
            download(ui, s, &path, &dst).await?;
        }
    }
    Ok(())
}

pub async fn worker(
    ui: Ui,
    sftp: Option<SftpSession>,
    mut requests: mpsc::UnboundedReceiver<Request>,
    ssh: Option<&crate::ssh::Handle>,
) {
    let mut edit = editor::Document::default();
    while let Some(req) = requests.recv().await {
        if let Err(e) = perform(&ui, sftp.as_ref(), req, ssh, &mut edit).await {
            ui.emit("fileError", format!("{e:#}"));
        }
        ui.emit("fileIdle", true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_new_names_to_single_components() {
        for name in ["", "..", ".", "../file", r"x\y", "C:ads", "a\0b"] {
            assert!(join("/", name, true).is_err())
        }
        assert_eq!(join("/", "项目 1", true).unwrap(), "/项目 1");
        assert_eq!(join("/usr/", "lib", true).unwrap(), "/usr/lib");
    }
    #[test]
    fn browses_project() {
        let listing = local_list(".".into()).unwrap();
        assert!(
            listing
                .entries
                .iter()
                .any(|e| e.name == "Cargo.toml" && !e.dir)
        );
        assert!(listing.entries.iter().any(|e| e.name == "src" && e.dir));
    }
}
